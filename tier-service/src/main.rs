mod compression;
mod ipc;
mod ramdisk;
mod watcher;

use std::path::PathBuf;
use std::sync::Arc;

use tier_core::journal::JournalDb;
use tier_core::models::RamDiskConfig;
use tokio::sync::{watch, Mutex};
use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;

use crate::ipc::ServiceState;
use crate::watcher::WatcherConfig;

const SERVICE_NAME: &str = "TierBoltService";

fn default_db_path(console_mode: bool) -> PathBuf {
    if let Ok(env_path) = std::env::var("TIERBOLT_DB_PATH") {
        return PathBuf::from(env_path);
    }
    if console_mode {
        PathBuf::from("tierbolt_journal.db")
    } else {
        PathBuf::from(r"C:\ProgramData\TierBolt\journal.db")
    }
}

fn init_logging() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(true)
        .try_init();
}

/// Core async runtime shared by `--console` dev mode and Windows Service mode.
///
/// 1. Opens `JournalDb` and runs `recover_incomplete_transactions()` BEFORE accepting IPC.
/// 2. Spawns the background process watcher (`sysinfo` 3s poll + 48h LRU eviction).
/// 3. Runs the Named Pipe IPC server (`\\.\pipe\SmartTierIPC`) until shutdown.
async fn run_service_runtime(
    db_path: PathBuf,
    shutdown_rx: watch::Receiver<bool>,
    active_ramdisk: Arc<Mutex<Option<RamDiskConfig>>>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    if let Some(parent) = db_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }

    info!(db = %db_path.display(), "Opening Write-Ahead Journal");
    let journal = JournalDb::open(&db_path)?;

    // Mandatory startup crash recovery BEFORE accepting any IPC requests
    match journal.recover_incomplete_transactions() {
        Ok(report) => {
            info!(
                total_incomplete = report.total_incomplete,
                rolled_back = report.rolled_back,
                completed = report.completed,
                errors = report.errors.len(),
                "Startup crash recovery finished"
            );
            for err in &report.errors {
                warn!(error = %err, "Recovery warning");
            }
        }
        Err(err) => {
            error!(%err, "Startup crash recovery failed");
            return Err(Box::new(err));
        }
    }

    let journal = Arc::new(Mutex::new(journal));
    let watcher_config = Arc::new(Mutex::new(WatcherConfig::default()));
    let state = Arc::new(ServiceState::new(
        Arc::clone(&journal),
        db_path.clone(),
        Arc::clone(&watcher_config),
        Arc::clone(&active_ramdisk),
    ));

    let watcher_handle = tokio::spawn(watcher::run_watcher(
        Arc::clone(&journal),
        db_path,
        Arc::clone(&watcher_config),
        Arc::clone(&active_ramdisk),
        shutdown_rx.clone(),
    ));

    let ipc_res = ipc::run_ipc_server(Arc::clone(&state), shutdown_rx).await;

    // Ensure RAMDisk is synced to persistent storage on shutdown
    {
        let rd_cfg = active_ramdisk.lock().await.clone();
        if let Some(rd_cfg) = rd_cfg {
            if let Ok(Err(err)) = tokio::task::spawn_blocking(move || {
                ramdisk::sync_ramdisk(&rd_cfg.mount_point, &rd_cfg.backup_dir)
            })
            .await
            {
                warn!(%err, "Failed to sync RAMDisk during shutdown");
            }
        }
    }

    let _ = watcher_handle.await;
    ipc_res?;
    Ok(())
}

fn main() {
    init_logging();

    let args: Vec<String> = std::env::args().collect();
    let console_mode = args.iter().any(|a| a == "--console");
    let db_path = default_db_path(console_mode);

    if console_mode {
        info!("Starting TierBolt Service in --console standalone dev mode");
        run_console_mode(db_path);
    } else {
        #[cfg(windows)]
        {
            info!("Starting TierBolt Service in Windows Service mode");
            if let Err(err) = windows_service::start_windows_service(db_path) {
                error!(%err, "Windows Service dispatcher failed");
                std::process::exit(1);
            }
        }
        #[cfg(not(windows))]
        {
            warn!("Non-Windows platform detected; falling back to console mode");
            run_console_mode(db_path);
        }
    }
}

fn run_console_mode(db_path: PathBuf) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("Failed to build Tokio runtime");

    rt.block_on(async move {
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let active_ramdisk = Arc::new(Mutex::new(None));

        let signal_tx = shutdown_tx.clone();
        tokio::spawn(async move {
            if tokio::signal::ctrl_c().await.is_ok() {
                info!("Ctrl+C received; initiating graceful shutdown");
                let _ = signal_tx.send(true);
            }
        });

        if let Err(err) = run_service_runtime(db_path, shutdown_rx, active_ramdisk).await {
            error!(%err, "Service runtime exited with error");
            std::process::exit(1);
        }
    });
}

#[cfg(windows)]
mod windows_service {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::PathBuf;
    use std::sync::{Arc, OnceLock};

    use tier_core::models::RamDiskConfig;
    use tokio::sync::{watch, Mutex};
    use tracing::{error, info, warn};
    use windows::core::PWSTR;
    use windows::Win32::Foundation::{ERROR_CALL_NOT_IMPLEMENTED, NO_ERROR};
    use windows::Win32::System::Services::{
        RegisterServiceCtrlHandlerExW, SetServiceStatus, StartServiceCtrlDispatcherW,
        SERVICE_ACCEPT_PRESHUTDOWN, SERVICE_ACCEPT_SHUTDOWN, SERVICE_ACCEPT_STOP,
        SERVICE_CONTROL_INTERROGATE, SERVICE_CONTROL_PRESHUTDOWN, SERVICE_CONTROL_SHUTDOWN,
        SERVICE_CONTROL_STOP, SERVICE_RUNNING, SERVICE_START_PENDING, SERVICE_STATUS,
        SERVICE_STATUS_CURRENT_STATE, SERVICE_STATUS_HANDLE, SERVICE_STOPPED,
        SERVICE_STOP_PENDING, SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS,
    };

    use crate::{default_db_path, ramdisk, run_service_runtime, SERVICE_NAME};

    struct ServiceControlContext {
        status_handle: SERVICE_STATUS_HANDLE,
        shutdown_tx: watch::Sender<bool>,
        active_ramdisk: Arc<Mutex<Option<RamDiskConfig>>>,
    }

    static DB_PATH_CELL: OnceLock<PathBuf> = OnceLock::new();

    fn to_wide(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn set_service_status(
        handle: SERVICE_STATUS_HANDLE,
        state: SERVICE_STATUS_CURRENT_STATE,
        controls_accepted: u32,
        wait_hint_ms: u32,
    ) {
        let status = SERVICE_STATUS {
            dwServiceType: SERVICE_WIN32_OWN_PROCESS,
            dwCurrentState: state,
            dwControlsAccepted: controls_accepted,
            dwWin32ExitCode: 0,
            dwServiceSpecificExitCode: 0,
            dwCheckPoint: 0,
            dwWaitHint: wait_hint_ms,
        };
        unsafe {
            let _ = SetServiceStatus(handle, &status);
        }
    }

    unsafe extern "system" fn service_ctrl_handler(
        dwcontrol: u32,
        _dweventtype: u32,
        _lpeventdata: *mut c_void,
        lpcontext: *mut c_void,
    ) -> u32 {
        if lpcontext.is_null() {
            return ERROR_CALL_NOT_IMPLEMENTED.0;
        }
        let ctx = &*(lpcontext as *const ServiceControlContext);

        match dwcontrol {
            SERVICE_CONTROL_PRESHUTDOWN | SERVICE_CONTROL_SHUTDOWN => {
                info!(
                    control = dwcontrol,
                    "Received Windows shutdown/preshutdown hook; syncing RAMDisk"
                );
                set_service_status(ctx.status_handle, SERVICE_STOP_PENDING, 0, 15_000);

                // Synchronously flush RAMDisk to persistent backup before OS shuts down
                let rd_cfg = ctx.active_ramdisk.blocking_lock().clone();
                if let Some(rd_cfg) = rd_cfg {
                    if let Err(err) =
                        ramdisk::sync_ramdisk(&rd_cfg.mount_point, &rd_cfg.backup_dir)
                    {
                        warn!(%err, "Failed to sync RAMDisk during SERVICE_CONTROL_PRESHUTDOWN");
                    }
                }

                let _ = ctx.shutdown_tx.send(true);
                NO_ERROR.0
            }
            SERVICE_CONTROL_STOP => {
                info!("Received SERVICE_CONTROL_STOP");
                set_service_status(ctx.status_handle, SERVICE_STOP_PENDING, 0, 5_000);
                let _ = ctx.shutdown_tx.send(true);
                NO_ERROR.0
            }
            SERVICE_CONTROL_INTERROGATE => NO_ERROR.0,
            _ => ERROR_CALL_NOT_IMPLEMENTED.0,
        }
    }

    unsafe extern "system" fn service_main(_argc: u32, _argv: *mut PWSTR) {
        let mut service_name_w = to_wide(SERVICE_NAME);
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let active_ramdisk = Arc::new(Mutex::new(None));

        let ctx = Box::new(ServiceControlContext {
            status_handle: SERVICE_STATUS_HANDLE::default(),
            shutdown_tx,
            active_ramdisk: Arc::clone(&active_ramdisk),
        });
        let ctx_ptr = Box::into_raw(ctx);

        let handle = match RegisterServiceCtrlHandlerExW(
            PWSTR(service_name_w.as_mut_ptr()),
            Some(service_ctrl_handler),
            Some(ctx_ptr as *const c_void),
        ) {
            Ok(h) => h,
            Err(err) => {
                error!(%err, "RegisterServiceCtrlHandlerExW failed");
                drop(Box::from_raw(ctx_ptr));
                return;
            }
        };

        (*ctx_ptr).status_handle = handle;
        set_service_status(handle, SERVICE_START_PENDING, 0, 5_000);

        let rt = match tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
        {
            Ok(r) => r,
            Err(err) => {
                error!(%err, "Failed to create Tokio runtime for Windows service");
                set_service_status(handle, SERVICE_STOPPED, 0, 0);
                drop(Box::from_raw(ctx_ptr));
                return;
            }
        };

        set_service_status(
            handle,
            SERVICE_RUNNING,
            SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN | SERVICE_ACCEPT_PRESHUTDOWN,
            0,
        );

        let db_path = DB_PATH_CELL
            .get()
            .cloned()
            .unwrap_or_else(|| default_db_path(false));

        if let Err(err) = rt.block_on(run_service_runtime(db_path, shutdown_rx, active_ramdisk)) {
            error!(%err, "Windows service runtime exited with error");
        }

        set_service_status(handle, SERVICE_STOPPED, 0, 0);
        drop(Box::from_raw(ctx_ptr));
    }

    pub fn start_windows_service(db_path: PathBuf) -> Result<(), windows::core::Error> {
        let _ = DB_PATH_CELL.set(db_path);
        let mut service_name_w = to_wide(SERVICE_NAME);

        let table = [
            SERVICE_TABLE_ENTRYW {
                lpServiceName: PWSTR(service_name_w.as_mut_ptr()),
                lpServiceProc: Some(service_main),
            },
            SERVICE_TABLE_ENTRYW {
                lpServiceName: PWSTR::null(),
                lpServiceProc: None,
            },
        ];

        unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) }
    }
}
