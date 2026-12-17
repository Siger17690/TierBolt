use std::sync::Arc;

use tier_core::journal::JournalDb;
use tier_core::models::{
    DashboardStats, IpcRequest, IpcResponse, RamDiskConfig, ScanConfig, PIPE_NAME,
};
use tier_core::mover::{boost_file, check_symlink_privilege, restore_file};
use tier_core::scanner::scan_directory;
use tokio::sync::{watch, Mutex};
use tracing::{error, info, warn};

use crate::compression;
use crate::ramdisk;
use crate::watcher::WatcherConfig;

/// Shared state accessible by both the IPC server and background service hooks.
pub struct ServiceState {
    pub journal: Arc<Mutex<JournalDb>>,
    pub watcher_config: Arc<Mutex<WatcherConfig>>,
    pub active_ramdisk: Arc<Mutex<Option<RamDiskConfig>>>,
    pub last_ramdisk_sync: Arc<Mutex<Option<u64>>>,
}

impl ServiceState {
    pub fn new(
        journal: Arc<Mutex<JournalDb>>,
        watcher_config: Arc<Mutex<WatcherConfig>>,
        active_ramdisk: Arc<Mutex<Option<RamDiskConfig>>>,
    ) -> Self {
        Self {
            journal,
            watcher_config,
            active_ramdisk,
            last_ramdisk_sync: Arc::new(Mutex::new(None)),
        }
    }

    pub async fn handle_request(&self, req: IpcRequest) -> IpcResponse {
        match req {
            IpcRequest::Ping => IpcResponse::Pong,

            IpcRequest::CheckSymlinkPrivilege => {
                IpcResponse::SymlinkPrivilege(check_symlink_privilege())
            }

            IpcRequest::GetDashboardStats => {
                let watcher_cfg = self.watcher_config.lock().await.clone();
                let symlink_ok = check_symlink_privilege();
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

            IpcRequest::ScanDirectory { root, config } => match scan_directory(&root, &config) {
                Ok(assets) => IpcResponse::ScanResult(assets),
                Err(err) => err_response("SCAN_FAILED", err.to_string()),
            },

            IpcRequest::BoostFile {
                source_path,
                target_path,
            } => {
                let db = self.journal.lock().await;
                match boost_file(&db, &source_path, &target_path) {
                    Ok(entry) => IpcResponse::BoostResult(entry),
                    Err(err) => err_response("BOOST_FAILED", err.to_string()),
                }
            }

            IpcRequest::RestoreFile {
                source_path,
                target_path,
            } => {
                let db = self.journal.lock().await;
                match restore_file(&db, &source_path, &target_path) {
                    Ok(entry) => IpcResponse::RestoreResult(entry),
                    Err(err) => err_response("RESTORE_FAILED", err.to_string()),
                }
            }

            IpcRequest::CompressFile { path, algo } => {
                let scan_cfg = ScanConfig::default();
                match compression::compress_path(&path, algo, &scan_cfg) {
                    Ok(_) => IpcResponse::Compressed { path, algo },
                    Err(err) => err_response("COMPRESSION_FAILED", err.to_string()),
                }
            }

            IpcRequest::RecoverJournal => {
                let db = self.journal.lock().await;
                match db.recover_incomplete_transactions() {
                    Ok(report) => IpcResponse::RecoveryReport(report),
                    Err(err) => err_response("RECOVERY_FAILED", err.to_string()),
                }
            }

            IpcRequest::GetRamDiskStatus => {
                let rd = self.active_ramdisk.lock().await.clone();
                let last_sync = *self.last_ramdisk_sync.lock().await;
                IpcResponse::RamDiskStatus(ramdisk::get_ramdisk_status(rd.as_ref(), last_sync))
            }

            IpcRequest::MountRamDisk(cfg) => match ramdisk::mount_ramdisk(&cfg) {
                Ok(status) => {
                    *self.active_ramdisk.lock().await = Some(cfg);
                    *self.last_ramdisk_sync.lock().await = status.last_synced_at;
                    IpcResponse::RamDiskStatus(status)
                }
                Err(err) => err_response("RAMDISK_MOUNT_FAILED", err.to_string()),
            },

            IpcRequest::UnmountRamDisk {
                mount_point,
                backup_dir,
            } => {
                match ramdisk::unmount_ramdisk(&mount_point, backup_dir.as_deref(), false) {
                    Ok(status) => {
                        *self.active_ramdisk.lock().await = None;
                        if status.last_synced_at.is_some() {
                            *self.last_ramdisk_sync.lock().await = status.last_synced_at;
                        }
                        IpcResponse::RamDiskStatus(status)
                    }
                    Err(err) => err_response("RAMDISK_UNMOUNT_FAILED", err.to_string()),
                }
            }

            IpcRequest::SyncRamDisk {
                mount_point,
                backup_dir,
            } => match ramdisk::sync_ramdisk(&mount_point, &backup_dir) {
                Ok((_, synced_at)) => {
                    *self.last_ramdisk_sync.lock().await = Some(synced_at);
                    let rd = self.active_ramdisk.lock().await.clone();
                    IpcResponse::RamDiskStatus(ramdisk::get_ramdisk_status(
                        rd.as_ref(),
                        Some(synced_at),
                    ))
                }
                Err(err) => err_response("RAMDISK_SYNC_FAILED", err.to_string()),
            },
        }
    }
}

fn err_response(code: &str, message: String) -> IpcResponse {
    IpcResponse::Error {
        code: code.to_string(),
        message,
    }
}

/// Runs the Windows Named Pipe IPC server on `\\.\pipe\SmartTierIPC`.
/// Reads newline-delimited JSON `IpcRequest` messages and replies with JSON `IpcResponse`.
#[cfg(windows)]
pub async fn run_ipc_server(
    state: Arc<ServiceState>,
    mut shutdown_rx: watch::Receiver<bool>,
) -> std::io::Result<()> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::windows::named_pipe::ServerOptions;

    info!(pipe = PIPE_NAME, "Starting Named Pipe IPC server");

    let mut server = ServerOptions::new()
        .first_pipe_instance(true)
        .create(PIPE_NAME)?;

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
                server = ServerOptions::new().create(PIPE_NAME)?;

                let state_clone = Arc::clone(&state);
                tokio::spawn(async move {
                    let (reader, mut writer) = tokio::io::split(connected_client);
                    let mut buf_reader = BufReader::new(reader);
                    let mut line = String::new();

                    loop {
                        line.clear();
                        match buf_reader.read_line(&mut line).await {
                            Ok(0) => break, // EOF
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
