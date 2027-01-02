use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use tier_core::journal::JournalDb;
use tier_core::models::{
    DashboardStats, IpcRequest, IpcResponse, RamDiskConfig, ScanConfig, PIPE_NAME,
};
use tier_core::mover::{boost_file, check_symlink_privilege, restore_file};
use tier_core::scanner::{scan_directory, validate_safe_path};
use tokio::sync::{watch, Mutex};
use tracing::{error, info, warn};

use crate::compression;
use crate::ramdisk;
use crate::watcher::WatcherConfig;

/// Shared state accessible by both the IPC server and background service hooks.
pub struct ServiceState {
    pub journal: Arc<Mutex<JournalDb>>,
    pub journal_path: PathBuf,
    pub watcher_config: Arc<Mutex<WatcherConfig>>,
    pub active_ramdisk: Arc<Mutex<Option<RamDiskConfig>>>,
    pub last_ramdisk_sync: Arc<Mutex<Option<u64>>>,
    symlink_privilege_ok: OnceLock<bool>,
}

impl ServiceState {
    pub fn new(
        journal: Arc<Mutex<JournalDb>>,
        journal_path: PathBuf,
        watcher_config: Arc<Mutex<WatcherConfig>>,
        active_ramdisk: Arc<Mutex<Option<RamDiskConfig>>>,
    ) -> Self {
        Self {
            journal,
            journal_path,
            watcher_config,
            active_ramdisk,
            last_ramdisk_sync: Arc::new(Mutex::new(None)),
            symlink_privilege_ok: OnceLock::new(),
        }
    }

    async fn cached_symlink_privilege(&self) -> bool {
        if let Some(&cached) = self.symlink_privilege_ok.get() {
            return cached;
        }
        let probed = tokio::task::spawn_blocking(check_symlink_privilege)
            .await
            .unwrap_or(false);
        let _ = self.symlink_privilege_ok.set(probed);
        probed
    }

    pub async fn handle_request(&self, req: IpcRequest) -> IpcResponse {
        match req {
            IpcRequest::Ping => IpcResponse::Pong,

            IpcRequest::CheckSymlinkPrivilege => {
                IpcResponse::SymlinkPrivilege(self.cached_symlink_privilege().await)
            }

            IpcRequest::GetDashboardStats => {
                let watcher_cfg = self.watcher_config.lock().await.clone();
                let symlink_ok = self.cached_symlink_privilege().await;
                let db = self.journal.lock().await;
                let boosted = db.list_active_boosted().unwrap_or_default();
                let ssd_used_bytes = db.total_boosted_bytes().unwrap_or(0);
                let active_boosted_projects = boosted.len();

                IpcResponse::DashboardStats(DashboardStats {
                    hdd_total_bytes: 0,
                    hdd_free_bytes: 0,
                    ssd_quota_bytes: watcher_cfg.ssd_quota_bytes,
                    ssd_used_bytes,
                    tbw_bytes: ssd_used_bytes,
                    active_boosted_projects,
                    symlink_privilege_ok: symlink_ok,
                })
            }

            IpcRequest::ScanDirectory { root, config } => {
                if let Err(err) = validate_safe_path(&root) {
                    return err_response("INVALID_PATH", err.to_string());
                }
                match tokio::task::spawn_blocking(move || scan_directory(&root, &config)).await {
                    Ok(Ok(assets)) => IpcResponse::ScanResult(assets),
                    Ok(Err(err)) => err_response("SCAN_FAILED", err.to_string()),
                    Err(err) => err_response("SCAN_FAILED", format!("Task join error: {err}")),
                }
            }

            IpcRequest::BoostFile {
                source_path,
                target_path,
            } => {
                if let Err(err) = validate_safe_path(&source_path).and_then(|_| validate_safe_path(&target_path)) {
                    return err_response("INVALID_PATH", err.to_string());
                }
                let cache_dir = self.watcher_config.lock().await.ssd_cache_dir.clone();
                if !is_path_inside_dir(&target_path, &cache_dir) {
                    return err_response(
                        "INVALID_TARGET_DIR",
                        format!(
                            "target_path {} must reside inside ssd_cache_dir {}",
                            target_path.display(),
                            cache_dir.display()
                        ),
                    );
                }
                let journal_path = self.journal_path.clone();
                match tokio::task::spawn_blocking(move || {
                    let db = JournalDb::open(&journal_path)?;
                    boost_file(&db, &source_path, &target_path)
                })
                .await
                {
                    Ok(Ok(entry)) => IpcResponse::BoostResult(entry),
                    Ok(Err(err)) => err_response("BOOST_FAILED", err.to_string()),
                    Err(err) => err_response("BOOST_FAILED", format!("Task join error: {err}")),
                }
            }

            IpcRequest::RestoreFile {
                source_path,
                target_path,
            } => {
                if let Err(err) = validate_safe_path(&source_path).and_then(|_| validate_safe_path(&target_path)) {
                    return err_response("INVALID_PATH", err.to_string());
                }
                let cache_dir = self.watcher_config.lock().await.ssd_cache_dir.clone();
                if !is_path_inside_dir(&target_path, &cache_dir) {
                    return err_response(
                        "INVALID_TARGET_DIR",
                        format!(
                            "target_path {} must reside inside ssd_cache_dir {}",
                            target_path.display(),
                            cache_dir.display()
                        ),
                    );
                }
                let journal_path = self.journal_path.clone();
                match tokio::task::spawn_blocking(move || {
                    let db = JournalDb::open(&journal_path)?;
                    restore_file(&db, &source_path, &target_path)
                })
                .await
                {
                    Ok(Ok(entry)) => IpcResponse::RestoreResult(entry),
                    Ok(Err(err)) => err_response("RESTORE_FAILED", err.to_string()),
                    Err(err) => err_response("RESTORE_FAILED", format!("Task join error: {err}")),
                }
            }

            IpcRequest::CompressFile { path, algo } => {
                if let Err(err) = validate_safe_path(&path) {
                    return err_response("INVALID_PATH", err.to_string());
                }
                let path_for_task = path.clone();
                match tokio::task::spawn_blocking(move || {
                    let scan_cfg = ScanConfig::default();
                    compression::compress_path(&path_for_task, algo, &scan_cfg)
                })
                .await
                {
                    Ok(Ok(_)) => IpcResponse::Compressed { path, algo },
                    Ok(Err(err)) => err_response("COMPRESSION_FAILED", err.to_string()),
                    Err(err) => err_response("COMPRESSION_FAILED", format!("Task join error: {err}")),
                }
            }

            IpcRequest::RecoverJournal => {
                let journal_path = self.journal_path.clone();
                match tokio::task::spawn_blocking(move || {
                    let db = JournalDb::open(&journal_path)?;
                    db.recover_incomplete_transactions()
                })
                .await
                {
                    Ok(Ok(report)) => IpcResponse::RecoveryReport(report),
                    Ok(Err(err)) => err_response("RECOVERY_FAILED", err.to_string()),
                    Err(err) => err_response("RECOVERY_FAILED", format!("Task join error: {err}")),
                }
            }

            IpcRequest::GetRamDiskStatus => {
                let rd = self.active_ramdisk.lock().await.clone();
                let last_sync = *self.last_ramdisk_sync.lock().await;
                match tokio::task::spawn_blocking(move || {
                    ramdisk::get_ramdisk_status(rd.as_ref(), last_sync)
                })
                .await
                {
                    Ok(status) => IpcResponse::RamDiskStatus(status),
                    Err(err) => {
                        err_response("RAMDISK_STATUS_FAILED", format!("Task join error: {err}"))
                    }
                }
            }

            IpcRequest::MountRamDisk(cfg) => {
                if let Err(err) = validate_safe_path(&cfg.mount_point)
                    .and_then(|_| validate_safe_path(&cfg.backup_dir))
                    .and_then(|_| validate_safe_path(&cfg.target_shader_dir))
                {
                    return err_response("INVALID_PATH", err.to_string());
                }
                let cfg_clone = cfg.clone();
                match tokio::task::spawn_blocking(move || ramdisk::mount_ramdisk(&cfg_clone)).await {
                    Ok(Ok(status)) => {
                        *self.active_ramdisk.lock().await = Some(cfg);
                        *self.last_ramdisk_sync.lock().await = status.last_synced_at;
                        IpcResponse::RamDiskStatus(status)
                    }
                    Ok(Err(err)) => err_response("RAMDISK_MOUNT_FAILED", err.to_string()),
                    Err(err) => {
                        err_response("RAMDISK_MOUNT_FAILED", format!("Task join error: {err}"))
                    }
                }
            }

            IpcRequest::UnmountRamDisk {
                mount_point,
                backup_dir,
            } => {
                if let Err(err) = validate_safe_path(&mount_point) {
                    return err_response("INVALID_PATH", err.to_string());
                }
                if let Some(ref bd) = backup_dir {
                    if let Err(err) = validate_safe_path(bd) {
                        return err_response("INVALID_PATH", err.to_string());
                    }
                }
                match tokio::task::spawn_blocking(move || {
                    ramdisk::unmount_ramdisk(&mount_point, backup_dir.as_deref(), false)
                })
                .await
                {
                    Ok(Ok(status)) => {
                        *self.active_ramdisk.lock().await = None;
                        if status.last_synced_at.is_some() {
                            *self.last_ramdisk_sync.lock().await = status.last_synced_at;
                        }
                        IpcResponse::RamDiskStatus(status)
                    }
                    Ok(Err(err)) => err_response("RAMDISK_UNMOUNT_FAILED", err.to_string()),
                    Err(err) => {
                        err_response("RAMDISK_UNMOUNT_FAILED", format!("Task join error: {err}"))
                    }
                }
            }

            IpcRequest::SyncRamDisk {
                mount_point,
                backup_dir,
            } => {
                if let Err(err) = validate_safe_path(&mount_point).and_then(|_| validate_safe_path(&backup_dir)) {
                    return err_response("INVALID_PATH", err.to_string());
                }
                let active_guard = self.active_ramdisk.lock().await.clone();
                if let Some(ref active) = active_guard {
                    if !active
                        .mount_point
                        .to_string_lossy()
                        .eq_ignore_ascii_case(&mount_point.to_string_lossy())
                    {
                        return err_response(
                            "INVALID_RAMDISK_MOUNT",
                            "mount_point does not match active mounted RAMDisk".to_string(),
                        );
                    }
                }
                match tokio::task::spawn_blocking(move || {
                    ramdisk::sync_ramdisk(&mount_point, &backup_dir)
                })
                .await
                {
                    Ok(Ok((_, synced_at))) => {
                        *self.last_ramdisk_sync.lock().await = Some(synced_at);
                        let rd = self.active_ramdisk.lock().await.clone();
                        match tokio::task::spawn_blocking(move || {
                            ramdisk::get_ramdisk_status(rd.as_ref(), Some(synced_at))
                        })
                        .await
                        {
                            Ok(status) => IpcResponse::RamDiskStatus(status),
                            Err(err) => err_response(
                                "RAMDISK_SYNC_FAILED",
                                format!("Task join error: {err}"),
                            ),
                        }
                    }
                    Ok(Err(err)) => err_response("RAMDISK_SYNC_FAILED", err.to_string()),
                    Err(err) => {
                        err_response("RAMDISK_SYNC_FAILED", format!("Task join error: {err}"))
                    }
                }
            }

            IpcRequest::UpdateConfig {
                ssd_cache_dir,
                ssd_quota_bytes,
                cooldown_secs,
                pinned_roots,
            } => {
                if let Err(err) = validate_safe_path(&ssd_cache_dir) {
                    return err_response("INVALID_PATH", err.to_string());
                }
                for root in &pinned_roots {
                    if let Err(err) = validate_safe_path(root) {
                        return err_response("INVALID_PATH", err.to_string());
                    }
                }
                let mut cfg = self.watcher_config.lock().await;
                cfg.ssd_cache_dir = ssd_cache_dir;
                // Enforce safe minimums so 0 cannot trigger immediate eviction / SSD TBW wear.
                cfg.ssd_quota_bytes = ssd_quota_bytes.max(1024 * 1024 * 1024);
                cfg.cooldown_secs = cooldown_secs.max(3600);
                cfg.pinned_roots = pinned_roots;
                IpcResponse::Ok
            }
        }
    }
}

fn is_path_inside_dir(path: &Path, dir: &Path) -> bool {
    let p = path.to_string_lossy().replace('/', "\\").to_ascii_lowercase();
    let d = dir
        .to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase();
    if d.is_empty() {
        return false;
    }
    p.starts_with(&format!("{d}\\"))
}

fn err_response(code: &str, message: String) -> IpcResponse {
    IpcResponse::Error {
        code: code.to_string(),
        message,
    }
}

/// Creates a Named Pipe instance secured with SDDL `D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;IU)`:
/// Full Control for LocalSystem (`SY`) and Builtin Administrators (`BA`),
/// Read/Write for Interactive Users (`IU`) only.
#[cfg(windows)]
fn create_secured_pipe(
    first_instance: bool,
) -> std::io::Result<tokio::net::windows::named_pipe::NamedPipeServer> {
    use std::ffi::c_void;
    use tokio::net::windows::named_pipe::ServerOptions;
    use windows::core::w;
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};

    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: SDDL literal is valid null-terminated UTF-16; `sd` is freed via `LocalFree` after pipe creation.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            w!("D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;IU)"),
            SDDL_REVISION_1,
            &mut sd,
            None,
        )
        .map_err(|_| std::io::Error::last_os_error())?;
    }

    let mut sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0,
        bInheritHandle: false.into(),
    };

    let mut opts = ServerOptions::new();
    if first_instance {
        opts.first_pipe_instance(true);
    }
    // SAFETY: `sa` points to a valid `SECURITY_ATTRIBUTES` + `PSECURITY_DESCRIPTOR` for the duration of this call.
    let res = unsafe { opts.create_with_security_attributes_raw(PIPE_NAME, &mut sa as *mut _ as *mut c_void) };
    unsafe {
        let _ = LocalFree(HLOCAL(sd.0));
    }
    res
}

/// Runs the Windows Named Pipe IPC server on `\\.\pipe\SmartTierIPC`.
/// Reads newline-delimited JSON `IpcRequest` messages and replies with JSON `IpcResponse`.
#[cfg(windows)]
pub async fn run_ipc_server(
    state: Arc<ServiceState>,
    mut shutdown_rx: watch::Receiver<bool>,
) -> std::io::Result<()> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    info!(pipe = PIPE_NAME, "Starting Named Pipe IPC server (SDDL ACL enabled)");

    let mut server = create_secured_pipe(true)?;

    loop {
        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    info!("IPC server received shutdown signal");
                    break;
                }
            }
            connect_res = server.connect() => {
                if let Err(err) = connect_res {
                    error!(%err, "Named pipe connect() failed");
                    continue;
                }

                let connected_client = server;
                server = match create_secured_pipe(false) {
                    Ok(s) => s,
                    Err(err) => {
                        error!(%err, "Failed to create next secured pipe instance; retrying");
                        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                        match create_secured_pipe(false) {
                            Ok(s) => s,
                            Err(e) => return Err(e),
                        }
                    }
                };

                let state_clone = Arc::clone(&state);
                tokio::spawn(async move {
                    let (reader, mut writer) = tokio::io::split(connected_client);
                    let mut buf_reader = BufReader::new(reader);
                    let mut line = String::new();

                    loop {
                        line.clear();
                        let read_res = {
                            use tokio::io::AsyncReadExt;
                            let mut limited = (&mut buf_reader).take(1024 * 1024);
                            limited.read_line(&mut line).await
                        };
                        match read_res {
                            Ok(0) => break, // EOF
                            Ok(n) if n >= 1024 * 1024 && !line.ends_with('\n') => {
                                warn!("IPC request exceeded 1 MiB limit; closing connection");
                                break;
                            }
                            Ok(_) => {
                                let trimmed = line.trim();
                                if trimmed.is_empty() {
                                    continue;
                                }

                                let response = match serde_json::from_str::<IpcRequest>(trimmed) {
                                    Ok(req) => state_clone.handle_request(req).await,
                                    Err(err) => {
                                        warn!(%err, "Invalid IPC JSON request");
                                        err_response("INVALID_REQUEST", err.to_string())
                                    }
                                };

                                match serde_json::to_string(&response) {
                                    Ok(mut json) => {
                                        json.push('\n');
                                        if let Err(err) = writer.write_all(json.as_bytes()).await {
                                            warn!(%err, "Failed to write IPC response");
                                            break;
                                        }
                                        let _ = writer.flush().await;
                                    }
                                    Err(err) => {
                                        error!(%err, "Failed to serialize IpcResponse");
                                    }
                                }
                            }
                            Err(err) => {
                                warn!(%err, "Error reading from Named Pipe client");
                                break;
                            }
                        }
                    }
                });
            }
        }
    }

    Ok(())
}

#[cfg(not(windows))]
pub async fn run_ipc_server(
    _state: Arc<ServiceState>,
    mut shutdown_rx: watch::Receiver<bool>,
) -> std::io::Result<()> {
    warn!(
        pipe = PIPE_NAME,
        "Named Pipe IPC server is only supported on Windows; waiting for shutdown"
    );
    let _ = shutdown_rx.changed().await;
    Ok(())
}
