use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager, State};
use sysinfo::{
    DiskKind, Disks, MemoryRefreshKind, ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System,
};
use tier_core::journal::JournalDb;
use tier_core::models::{
    CacheValidationReport, CompressionAlgo, DashboardStats, IpcRequest, IpcResponse,
    MIN_SSD_FREE_SPACE_BYTES, PIPE_NAME, RamDiskConfig, RamDiskStatus, ScanConfig, ScannedAsset,
};
use tier_core::mover::{
    boost_file, check_symlink_privilege as core_check_symlink_privilege, restore_file,
};
use tier_core::scanner::{is_blacklisted, scan_directory, validate_safe_path};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AppMode {
    Portable,
    Installed,
}

#[derive(Debug, Clone, Serialize)]
pub struct RuntimeInfo {
    pub mode: AppMode,
    pub service_connected: bool,
    pub journal_path: String,
    pub symlink_privilege_ok: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiscoveredGame {
    pub name: String,
    pub root_path: String,
    pub launcher: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TransferProgressEvent {
    pub project_root: String,
    pub current_file: String,
    pub file_index: usize,
    pub total_files: usize,
    pub bytes_done: u64,
    pub total_bytes: u64,
    pub percent: f64,
    pub speed_mb_s: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct StorageDriveInfo {
    pub name: String,
    pub mount_point: String,
    pub kind: String,
    pub bus_type: String,
    pub hardware_label: String,
    pub model: String,
    pub speed_tier: u8,
    pub file_system: String,
    pub total_bytes: u64,
    pub available_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct DriveBenchmarkResult {
    pub path: String,
    pub size_mb: u64,
    pub write_mb_s: f64,
    pub read_mb_s: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct BoostProjectResult {
    pub boosted_count: usize,
    pub copied_bytes: u64,
    pub total_candidate_bytes: u64,
    pub coverage_pct: f64,
    pub skipped_due_to_quota_bytes: u64,
    pub needs_more_quota: bool,
    pub recommended_quota_gb: u64,
    pub stopped_by_free_space_guardrail: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatcherProjectInfo {
    pub id: String,
    pub name: String,
    pub root_path: String,
    pub pinned: bool,
    #[serde(default)]
    pub auto_boost_on_exit: bool,
    pub on_hdd: bool,
    pub boosted_bytes: u64,
    pub total_size_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
struct AutoBoostStartedEvent {
    project_id: String,
    project_name: String,
    root_path: String,
}

#[derive(Debug, Clone, Serialize)]
struct AutoBoostFailedEvent {
    project_id: String,
    project_name: String,
    error: String,
}

#[derive(Debug, Clone)]
pub struct SharedWatcherConfig {
    pub projects: Vec<WatcherProjectInfo>,
    pub ignored_roots: Vec<String>,
    pub auto_watcher_enabled: bool,
    pub auto_boost_on_exit: bool,
    pub ssd_cache_dir: PathBuf,
    pub ssd_quota_bytes: u64,
    pub lru_cooldown_hours: u64,
}

impl Default for SharedWatcherConfig {
    fn default() -> Self {
        Self {
            projects: Vec::new(),
            ignored_roots: Vec::new(),
            auto_watcher_enabled: true,
            auto_boost_on_exit: false,
            ssd_cache_dir: PathBuf::from(r"C:\SmartTierCache"),
            ssd_quota_bytes: 50 * 1024 * 1024 * 1024,
            lru_cooldown_hours: 72,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct LiveSystemMonitor {
    pub total_ram_bytes: u64,
    pub used_ram_bytes: u64,
    pub available_ram_bytes: u64,
    pub standby_cache_bytes: u64,
    pub disk_read_bytes_per_sec: u64,
    pub disk_write_bytes_per_sec: u64,
}

pub struct MonitorState {
    sys: System,
    last_sample: Option<Instant>,
    last_read_bytes: u64,
    last_write_bytes: u64,
}

impl Default for MonitorState {
    fn default() -> Self {
        Self {
            sys: System::new(),
            last_sample: None,
            last_read_bytes: 0,
            last_write_bytes: 0,
        }
    }
}

#[derive(Default)]
pub struct AppState {
    pub watcher_config: Arc<Mutex<SharedWatcherConfig>>,
    pub active_project_ops: Arc<Mutex<HashSet<String>>>,
    pub cancel_project_ops: Arc<Mutex<HashSet<String>>>,
    pub active_ramdisk_backup: Arc<Mutex<Option<(PathBuf, PathBuf)>>>,
    pub any_game_running: Arc<AtomicBool>,
    pub monitor_state: Arc<Mutex<MonitorState>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CompressProjectResult {
    pub compressed_count: usize,
    pub original_bytes: u64,
    pub compressed_bytes: u64,
    pub saved_bytes: u64,
}

#[cfg(windows)]
fn get_compressed_file_size_win(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::GetLastError;
    use windows::Win32::Storage::FileSystem::GetCompressedFileSizeW;

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let mut high: u32 = 0;
        let low = GetCompressedFileSizeW(PCWSTR(wide.as_ptr()), Some(&mut high));
        if low == u32::MAX && GetLastError().0 != 0 {
            None
        } else {
            Some(((high as u64) << 32) | (low as u64))
        }
    }
}

#[cfg(not(windows))]
fn get_compressed_file_size_win(path: &Path) -> Option<u64> {
    std::fs::metadata(path).ok().map(|m| m.len())
}

fn is_project_cancelled(cancel_ops: Option<&Arc<Mutex<HashSet<String>>>>, key: &str) -> bool {
    cancel_ops
        .and_then(|ops| ops.lock().ok().map(|g| g.contains(key)))
        .unwrap_or(false)
}

fn clear_project_cancelled(cancel_ops: Option<&Arc<Mutex<HashSet<String>>>>, key: &str) {
    if let Some(ops) = cancel_ops {
        if let Ok(mut g) = ops.lock() {
            g.remove(key);
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PrewarmResult {
    pub files_warmed: usize,
    pub bytes_warmed: u64,
    pub shader_files_warmed: usize,
    pub shader_bytes_warmed: u64,
    pub available_ram_before_bytes: u64,
    pub ram_budget_bytes: u64,
    pub skipped_due_to_ram_limit: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ShaderCacheEntry {
    pub name: String,
    pub path: String,
    pub exists: bool,
    pub size_bytes: u64,
    pub drive_letter: String,
    pub on_ssd: bool,
}

fn normalize_project_op_key(project_root: &str) -> String {
    project_root
        .trim_end_matches(|c| c == '\\' || c == '/')
        .to_ascii_lowercase()
}

struct ProjectOpGuard {
    active_ops: Arc<Mutex<HashSet<String>>>,
    key: String,
}

impl ProjectOpGuard {
    fn try_acquire(
        active_ops: &Arc<Mutex<HashSet<String>>>,
        project_root: &str,
        op_name: &str,
    ) -> Result<Self, String> {
        let key = normalize_project_op_key(project_root);
        let mut guard = active_ops
            .lock()
            .map_err(|_| "project operation lock poisoned".to_string())?;
        if !guard.insert(key.clone()) {
            return Err(format!(
                "Another operation is already in progress for '{}' (cannot start {})",
                project_root, op_name
            ));
        }
        Ok(Self {
            active_ops: Arc::clone(active_ops),
            key,
        })
    }
}

impl Drop for ProjectOpGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.active_ops.lock() {
            guard.remove(&self.key);
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct GameActivityEvent {
    pub project_id: String,
    pub status: String,
    pub last_played_at: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct GameAutoAddedEvent {
    pub id: String,
    pub name: String,
    pub root_path: String,
    pub total_size_bytes: u64,
    pub asset_count: usize,
    pub last_played_at: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PostGameNotificationEvent {
    pub project_id: String,
    pub project_name: String,
    pub copied_bytes: u64,
    pub total_candidate_bytes: u64,
    pub coverage_pct: f64,
    pub needs_more_quota: bool,
    pub recommended_quota_gb: u64,
    pub stopped_by_free_space: bool,
}

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn sanitize_game_folder_name(root: &Path) -> String {
    let raw = root
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("GameCache");
    let cleaned: String = raw
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            _ => c,
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "GameCache".to_string()
    } else {
        trimmed.to_string()
    }
}

fn per_game_cache_root(ssd_cache_root: &Path, project_root: &Path) -> PathBuf {
    ssd_cache_root.join(sanitize_game_folder_name(project_root))
}

fn available_disk_bytes_for_path(path: &Path) -> u64 {
    let disks = Disks::new_with_refreshed_list();
    let target_lower = path.to_string_lossy().to_ascii_lowercase();
    let mut best_len = 0usize;
    let mut best_avail = 0u64;
    for disk in disks.list() {
        let mp = disk.mount_point().to_string_lossy().to_ascii_lowercase();
        if target_lower.starts_with(&mp) && mp.len() >= best_len {
            best_len = mp.len();
            best_avail = disk.available_space();
        }
    }
    best_avail
}

fn merge_portable_into_installed(portable_dir: &Path, installed_dir: &Path) {
    let marker = portable_dir.join(".merged_to_installed");
    if marker.exists() {
        return;
    }

    // Merge projects.json (dedup by root_path case-insensitive)
    let port_proj = portable_dir.join("projects.json");
    let inst_proj = installed_dir.join("projects.json");
    if port_proj.exists() {
        if let Ok(port_raw) = std::fs::read_to_string(&port_proj) {
            if let Ok(port_arr) = serde_json::from_str::<Vec<serde_json::Value>>(&port_raw) {
                let mut merged = if inst_proj.exists() {
                    std::fs::read_to_string(&inst_proj)
                        .ok()
                        .and_then(|s| serde_json::from_str::<Vec<serde_json::Value>>(&s).ok())
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };
                for item in port_arr {
                    let root = item
                        .get("root_path")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    let exists = !root.is_empty()
                        && merged.iter().any(|m| {
                            m.get("root_path")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_ascii_lowercase()
                                == root
                        });
                    if !exists {
                        merged.push(item);
                    }
                }
                if let Ok(json) = serde_json::to_string_pretty(&merged) {
                    let _ = std::fs::write(&inst_proj, json);
                }
            }
        }
    }

    // Copy settings/activity/ignored if missing in installed dir
    for fname in ["settings.json", "activity.json", "ignored.json"] {
        let src = portable_dir.join(fname);
        let dst = installed_dir.join(fname);
        if src.exists() && !dst.exists() {
            let _ = std::fs::copy(&src, &dst);
        }
    }

    let _ = std::fs::write(&marker, b"merged");
}

/// Detects whether TierBolt is running in Portable mode (`TIERBOLT_PORTABLE=1` or `portable.flag`
/// next to the executable) vs Installed mode (`%LOCALAPPDATA%\TierBolt`).
/// If Portable is launched on a PC that already has Installed TierBolt data, merges any prior
/// portable data into Installed and runs with the unified Installed data directory.
fn detect_app_mode() -> (AppMode, PathBuf) {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()));

    let portable_env = std::env::var("TIERBOLT_PORTABLE")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);

    let portable_flag = exe_dir
        .as_ref()
        .map(|d| d.join("portable.flag").exists())
        .unwrap_or(false);

    let local_app_data = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let installed_dir = local_app_data.join("TierBolt");
    let installed_db = installed_dir.join("journal.db");

    if portable_env || portable_flag {
        let base = exe_dir.unwrap_or_else(|| PathBuf::from("."));
        let portable_dir = base.join("data");
        if installed_db.exists() {
            if portable_dir.exists() {
                merge_portable_into_installed(&portable_dir, &installed_dir);
            }
            return (AppMode::Installed, installed_db);
        }
        let _ = std::fs::create_dir_all(&portable_dir);
        return (AppMode::Portable, portable_dir.join("journal.db"));
    }

    let _ = std::fs::create_dir_all(&installed_dir);
    (AppMode::Installed, installed_db)
}

fn journal_path() -> PathBuf {
    detect_app_mode().1
}

fn log_file_path() -> PathBuf {
    let jpath = journal_path();
    jpath
        .parent()
        .map(|p| p.join("tierbolt.log"))
        .unwrap_or_else(|| PathBuf::from("tierbolt.log"))
}

fn append_log(level: &str, message: &str) {
    let path = log_file_path();
    if let Ok(meta) = std::fs::metadata(&path) {
        if meta.len() > 512 * 1024 {
            if let Ok(content) = std::fs::read(&path) {
                let keep_from = content.len().saturating_sub(256 * 1024);
                let start = content[keep_from..]
                    .iter()
                    .position(|&b| b == b'\n')
                    .map(|idx| keep_from + idx + 1)
                    .unwrap_or(keep_from);
                let _ = std::fs::write(&path, &content[start..]);
            }
        }
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let ts = now_epoch_secs();
        let _ = writeln!(file, "[{ts}] [{level}] {message}");
    }
}

/// Sends an `IpcRequest` over the local Named Pipe (`\\.\pipe\SmartTierIPC`) to `tier-service`.
/// Returns `Err` if the service is not running or communication fails so callers can fall back to `tier_core`.
fn send_ipc_request(req: &IpcRequest) -> Result<IpcResponse, String> {
    let mut pipe = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(PIPE_NAME)
        .map_err(|e| format!("failed to connect to {PIPE_NAME}: {e}"))?;

    let mut payload = serde_json::to_string(req).map_err(|e| e.to_string())?;
    payload.push('\n');
    pipe.write_all(payload.as_bytes()).map_err(|e| e.to_string())?;
    pipe.flush().map_err(|e| e.to_string())?;

    let mut reader = BufReader::new(pipe);
    let mut line = String::new();
    reader.read_line(&mut line).map_err(|e| e.to_string())?;

    let resp: IpcResponse = serde_json::from_str(line.trim()).map_err(|e| e.to_string())?;
    if let IpcResponse::Error { code, message } = resp {
        return Err(format!("[{code}] {message}"));
    }
    Ok(resp)
}

#[tauri::command]
fn get_runtime_info() -> RuntimeInfo {
    let (mode, jpath) = detect_app_mode();
    let service_connected = matches!(send_ipc_request(&IpcRequest::Ping), Ok(IpcResponse::Pong));
    RuntimeInfo {
        mode,
        service_connected,
        journal_path: jpath.to_string_lossy().into_owned(),
        symlink_privilege_ok: core_check_symlink_privilege(),
    }
}

#[tauri::command]
async fn get_dashboard_stats(
    ssd_cache_path: Option<String>,
    ssd_quota_gb: Option<u64>,
) -> Result<DashboardStats, String> {
    tokio::task::spawn_blocking(move || {
        if let Ok(IpcResponse::DashboardStats(stats)) =
            send_ipc_request(&IpcRequest::GetDashboardStats)
        {
            return Ok(stats);
        }

        let disks = Disks::new_with_refreshed_list();
        let cache_prefix = ssd_cache_path
            .as_deref()
            .unwrap_or("C:\\")
            .chars()
            .take(2)
            .collect::<String>()
            .to_ascii_lowercase();

        let mut hdd_total_bytes: u64 = 0;
        let mut hdd_free_bytes: u64 = 0;
        for disk in disks.list() {
            let mount = disk.mount_point().to_string_lossy().to_ascii_lowercase();
            if !mount.starts_with(&cache_prefix) && disk.total_space() > 0 {
                hdd_total_bytes += disk.total_space();
                hdd_free_bytes += disk.available_space();
            }
        }
        // Single-drive machines: fall back to summing all mounted disks if no secondary drive exists
        if hdd_total_bytes == 0 {
            for disk in disks.list() {
                hdd_total_bytes += disk.total_space();
                hdd_free_bytes += disk.available_space();
            }
        }

        let jpath = journal_path();
        let (ssd_used_bytes, active_boosted_projects) = match JournalDb::open(&jpath) {
            Ok(db) => {
                let used = db.total_boosted_bytes().unwrap_or(0);
                let active = db.list_active_boosted().map(|v| v.len()).unwrap_or(0);
                (used, active)
            }
            Err(_) => (0, 0),
        };

        let ssd_quota_bytes = ssd_quota_gb.unwrap_or(50) * 1024 * 1024 * 1024;

        Ok(DashboardStats {
            hdd_total_bytes,
            hdd_free_bytes,
            ssd_quota_bytes,
            ssd_used_bytes,
            tbw_bytes: ssd_used_bytes,
            active_boosted_projects,
            symlink_privilege_ok: core_check_symlink_privilege(),
        })
    })
    .await
    .map_err(|e| format!("dashboard stats task failed: {e}"))?
}

#[tauri::command]
fn check_symlink_privilege() -> Result<bool, String> {
    if let Ok(IpcResponse::SymlinkPrivilege(ok)) =
        send_ipc_request(&IpcRequest::CheckSymlinkPrivilege)
    {
        return Ok(ok);
    }
    Ok(core_check_symlink_privilege())
}

fn scan_folder_sync(root: String, config: Option<ScanConfig>) -> Result<Vec<ScannedAsset>, String> {
    let scan_cfg = config.unwrap_or_default();
    let root_path = PathBuf::from(&root);
    validate_safe_path(&root_path).map_err(|e| e.to_string())?;

    if let Ok(IpcResponse::ScanResult(assets)) = send_ipc_request(&IpcRequest::ScanDirectory {
        root: root_path.clone(),
        config: scan_cfg.clone(),
    }) {
        return Ok(assets);
    }

    scan_directory(&root_path, &scan_cfg).map_err(|e| e.to_string())
}

#[tauri::command]
async fn scan_folder(root: String, config: Option<ScanConfig>) -> Result<Vec<ScannedAsset>, String> {
    tokio::task::spawn_blocking(move || scan_folder_sync(root, config))
        .await
        .map_err(|e| format!("scan_folder task failed: {e}"))?
}

fn emit_progress(
    app: &tauri::AppHandle,
    project_root: &str,
    current_file: &std::path::Path,
    file_index: usize,
    total_files: usize,
    bytes_done: u64,
    total_bytes: u64,
    started: Instant,
) {
    let elapsed = started.elapsed().as_secs_f64().max(0.001);
    let speed_mb_s = (bytes_done as f64 / (1024.0 * 1024.0)) / elapsed;
    let percent = if total_bytes > 0 {
        ((bytes_done as f64 / total_bytes as f64) * 100.0).min(100.0)
    } else {
        100.0
    };
    let _ = app.emit(
        "transfer-progress",
        TransferProgressEvent {
            project_root: project_root.to_string(),
            current_file: current_file.to_string_lossy().into_owned(),
            file_index,
            total_files,
            bytes_done,
            total_bytes,
            percent,
            speed_mb_s,
        },
    );
}

fn execute_boost_project(
    app: &tauri::AppHandle,
    project_root: String,
    ssd_cache_root: String,
    config: Option<ScanConfig>,
    quota_bytes: Option<u64>,
    cancel_ops: Option<&Arc<Mutex<HashSet<String>>>>,
) -> Result<BoostProjectResult, String> {
    let op_key = normalize_project_op_key(&project_root);
    clear_project_cancelled(cancel_ops, &op_key);
    let cfg = config.unwrap_or_default();
    let root_path = PathBuf::from(&project_root);
    let cache_base = PathBuf::from(&ssd_cache_root);
    validate_safe_path(&root_path).map_err(|e| e.to_string())?;
    validate_safe_path(&cache_base).map_err(|e| e.to_string())?;
    let game_cache_root = per_game_cache_root(&cache_base, &root_path);
    let assets = scan_folder_sync(project_root.clone(), Some(cfg))?;
    let total_files = assets.len();
    let total_candidate_bytes: u64 = assets.iter().map(|a| a.size_bytes).sum();
    let started = Instant::now();

    let journal = JournalDb::open(&journal_path()).map_err(|e| e.to_string())?;
    let current_used_bytes = journal.total_boosted_bytes().unwrap_or(0);
    let quota_limit = quota_bytes.unwrap_or(50 * 1024 * 1024 * 1024);
    let mut remaining_quota = quota_limit.saturating_sub(current_used_bytes);
    let mut ssd_avail = available_disk_bytes_for_path(&cache_base);

    let mut boosted_count = 0usize;
    let mut copied_bytes = 0u64;
    let mut skipped_due_to_quota_bytes = 0u64;
    let mut stopped_by_free_space_guardrail = false;
    let mut last_file_err: Option<String> = None;

    let mut cancelled = false;
    for (idx, asset) in assets.into_iter().enumerate() {
        if is_project_cancelled(cancel_ops, &op_key) {
            cancelled = true;
            append_log(
                "INFO",
                &format!(
                    "boost_project '{}' cancelled by user after {} file(s)",
                    project_root, boosted_count
                ),
            );
            break;
        }
        // 15 GB minimum Windows free space guardrail
        if ssd_avail < MIN_SSD_FREE_SPACE_BYTES.saturating_add(asset.size_bytes) {
            stopped_by_free_space_guardrail = true;
            break;
        }

        // Quota guardrail (Partial Boost: skip oversized files and try smaller fitting ones)
        if asset.size_bytes > remaining_quota {
            skipped_due_to_quota_bytes = skipped_due_to_quota_bytes.saturating_add(asset.size_bytes);
            continue;
        }

        emit_progress(
            app,
            &project_root,
            &asset.relative_path,
            idx + 1,
            total_files,
            copied_bytes,
            total_candidate_bytes,
            started,
        );

        let target_path = game_cache_root.join(&asset.relative_path);
        let req = IpcRequest::BoostFile {
            source_path: asset.path.clone(),
            target_path: target_path.clone(),
        };

        if send_ipc_request(&req).is_ok() {
            boosted_count += 1;
        } else if let Err(err) = boost_file(&journal, &asset.path, &target_path) {
            let is_fatal_symlink_err = matches!(err, tier_core::models::CoreError::SymlinkPrivilegeDenied);
            let msg = err.to_string();
            append_log(
                "WARN",
                &format!("Skipping file '{}': {}", asset.path.display(), msg),
            );
            last_file_err = Some(msg.clone());
            if is_fatal_symlink_err
                || msg.contains("448")
                || msg.contains("untrusted mount point")
            {
                break;
            }
            continue;
        } else {
            boosted_count += 1;
        }

        copied_bytes = copied_bytes.saturating_add(asset.size_bytes);
        remaining_quota = remaining_quota.saturating_sub(asset.size_bytes);
        ssd_avail = ssd_avail.saturating_sub(asset.size_bytes);

        emit_progress(
            app,
            &project_root,
            &asset.relative_path,
            idx + 1,
            total_files,
            copied_bytes,
            total_candidate_bytes,
            started,
        );
    }

    clear_project_cancelled(cancel_ops, &op_key);
    if boosted_count == 0 && !cancelled {
        if let Some(err) = last_file_err {
            return Err(err);
        }
    }

    let coverage_pct = if total_candidate_bytes == 0 {
        100.0
    } else {
        ((copied_bytes as f64 / total_candidate_bytes as f64) * 100.0).min(100.0)
    };
    let needs_more_quota = skipped_due_to_quota_bytes > 0;
    let needed_total_bytes = current_used_bytes.saturating_add(total_candidate_bytes);
    let recommended_quota_gb = ((needed_total_bytes as f64 / (1024.0 * 1024.0 * 1024.0)).ceil() as u64).max(10);

    append_log(
        "INFO",
        &format!(
            "boost_project '{}': boosted_count={} copied_bytes={} total_candidate_bytes={} coverage={:.1}% needs_more_quota={} free_space_guardrail={}",
            project_root,
            boosted_count,
            copied_bytes,
            total_candidate_bytes,
            coverage_pct,
            needs_more_quota,
            stopped_by_free_space_guardrail
        ),
    );

    Ok(BoostProjectResult {
        boosted_count,
        copied_bytes,
        total_candidate_bytes,
        coverage_pct,
        skipped_due_to_quota_bytes,
        needs_more_quota,
        recommended_quota_gb,
        stopped_by_free_space_guardrail,
    })
}

#[tauri::command]
async fn boost_single_file(
    state: State<'_, AppState>,
    project_root: String,
    relative_path: String,
    ssd_cache_root: String,
    quota_bytes: Option<u64>,
) -> Result<u64, String> {
    let op_guard = ProjectOpGuard::try_acquire(&state.active_project_ops, &project_root, "boost")?;
    tokio::task::spawn_blocking(move || {
        let _op_guard = op_guard;
        let root_path = PathBuf::from(&project_root);
        let cache_base = PathBuf::from(&ssd_cache_root);
        let rel_path = PathBuf::from(&relative_path);
        validate_safe_path(&root_path).map_err(|e| e.to_string())?;
        validate_safe_path(&cache_base).map_err(|e| e.to_string())?;
        if rel_path.is_absolute()
            || rel_path
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir | std::path::Component::Prefix(_)))
        {
            return Err("Invalid relative file path".to_string());
        }

        let source_path = root_path.join(&rel_path);
        let game_cache_root = per_game_cache_root(&cache_base, &root_path);
        let target_path = game_cache_root.join(&rel_path);
        validate_safe_path(&source_path).map_err(|e| e.to_string())?;
        validate_safe_path(&target_path).map_err(|e| e.to_string())?;

        let meta = std::fs::symlink_metadata(&source_path)
            .map_err(|e| format!("Failed to read file metadata: {e}"))?;
        if meta.file_type().is_symlink() {
            return Err("File is already linked on SSD Cache".to_string());
        }
        let file_size = meta.len();

        let ssd_avail = available_disk_bytes_for_path(&cache_base);
        if ssd_avail < MIN_SSD_FREE_SPACE_BYTES.saturating_add(file_size) {
            return Err("Stopped by 15 GB minimum Windows free-space guardrail on SSD".to_string());
        }

        let journal = JournalDb::open(&journal_path()).map_err(|e| e.to_string())?;
        let current_used_bytes = journal.total_boosted_bytes().unwrap_or(0);
        let quota_limit = quota_bytes.unwrap_or(50 * 1024 * 1024 * 1024);
        let remaining_quota = quota_limit.saturating_sub(current_used_bytes);
        if file_size > remaining_quota {
            return Err(format!(
                "File exceeds remaining SSD cache quota ({:.2} GB needed, {:.2} GB remaining)",
                file_size as f64 / (1024.0 * 1024.0 * 1024.0),
                remaining_quota as f64 / (1024.0 * 1024.0 * 1024.0)
            ));
        }

        let req = IpcRequest::BoostFile {
            source_path: source_path.clone(),
            target_path: target_path.clone(),
        };
        if send_ipc_request(&req).is_err() {
            boost_file(&journal, &source_path, &target_path).map_err(|e| e.to_string())?;
        }

        append_log(
            "INFO",
            &format!(
                "boost_single_file '{}' -> '{}' ({} bytes)",
                source_path.display(),
                target_path.display(),
                file_size
            ),
        );
        Ok(file_size)
    })
    .await
    .map_err(|e| format!("boost_single_file task failed: {e}"))?
}

#[tauri::command]
async fn restore_single_file(
    state: State<'_, AppState>,
    project_root: String,
    relative_path: String,
    ssd_cache_root: String,
) -> Result<u64, String> {
    let op_guard = ProjectOpGuard::try_acquire(&state.active_project_ops, &project_root, "restore")?;
    let cancel_ops = Arc::clone(&state.cancel_project_ops);
    tokio::task::spawn_blocking(move || {
        let _op_guard = op_guard;
        let op_key = normalize_project_op_key(&project_root);
        clear_project_cancelled(Some(&cancel_ops), &op_key);
        let root_path = PathBuf::from(&project_root);
        let cache_base = PathBuf::from(&ssd_cache_root);
        let rel_path = PathBuf::from(&relative_path);
        validate_safe_path(&root_path).map_err(|e| e.to_string())?;
        validate_safe_path(&cache_base).map_err(|e| e.to_string())?;
        if rel_path.is_absolute()
            || rel_path
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir | std::path::Component::Prefix(_)))
        {
            return Err("Invalid relative file path".to_string());
        }

        let source_path = root_path.join(&rel_path);
        validate_safe_path(&source_path).map_err(|e| e.to_string())?;

        let game_cache_root = per_game_cache_root(&cache_base, &root_path);
        let per_game_ssd_path = game_cache_root.join(&rel_path);
        let legacy_ssd_path = cache_base.join(&rel_path);
        let target_path = if per_game_ssd_path.exists() {
            per_game_ssd_path
        } else {
            legacy_ssd_path
        };
        validate_safe_path(&target_path).map_err(|e| e.to_string())?;
        if !target_path.exists() {
            return Err(format!(
                "Cached SSD file not found: {}",
                target_path.display()
            ));
        }

        let file_size = std::fs::metadata(&target_path)
            .map(|m| m.len())
            .unwrap_or(0);

        let journal = JournalDb::open(&journal_path()).map_err(|e| e.to_string())?;
        let req = IpcRequest::RestoreFile {
            source_path: source_path.clone(),
            target_path: target_path.clone(),
        };
        if send_ipc_request(&req).is_err() {
            restore_file(&journal, &source_path, &target_path).map_err(|e| e.to_string())?;
        }

        clear_project_cancelled(Some(&cancel_ops), &op_key);
        append_log(
            "INFO",
            &format!(
                "restore_single_file '{}' <- '{}' ({} bytes)",
                source_path.display(),
                target_path.display(),
                file_size
            ),
        );
        Ok(file_size)
    })
    .await
    .map_err(|e| format!("restore_single_file task failed: {e}"))?
}

#[derive(Debug, Clone, Serialize)]
pub struct AssetFolderInfo {
    pub relative_dir: String,
    pub file_count: usize,
    pub total_bytes: u64,
    pub is_junction: bool,
}

fn is_dir_reparse_point(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

fn copy_dir_all_verified(src: &Path, dst: &Path) -> Result<(usize, u64), String> {
    std::fs::create_dir_all(dst).map_err(|e| format!("Failed to create dir {}: {e}", dst.display()))?;
    let mut files = 0usize;
    let mut bytes = 0u64;
    let entries =
        std::fs::read_dir(src).map_err(|e| format!("Failed to read dir {}: {e}", src.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        let meta = std::fs::symlink_metadata(&src_path).map_err(|e| e.to_string())?;
        if meta.is_dir() {
            let (f, b) = copy_dir_all_verified(&src_path, &dst_path)?;
            files += f;
            bytes = bytes.saturating_add(b);
        } else {
            let expected = meta.len();
            let copied = std::fs::copy(&src_path, &dst_path)
                .map_err(|e| format!("Failed to copy {}: {e}", src_path.display()))?;
            if copied != expected {
                return Err(format!(
                    "Size mismatch copying {}: expected {expected}, got {copied}",
                    src_path.display()
                ));
            }
            files += 1;
            bytes = bytes.saturating_add(copied);
        }
    }
    Ok((files, bytes))
}

fn count_dir_files_and_bytes(dir: &Path) -> Result<(usize, u64), String> {
    let mut files = 0usize;
    let mut bytes = 0u64;
    for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        if meta.is_dir() {
            let (f, b) = count_dir_files_and_bytes(&path)?;
            files += f;
            bytes = bytes.saturating_add(b);
        } else {
            files += 1;
            bytes = bytes.saturating_add(meta.len());
        }
    }
    Ok((files, bytes))
}

#[tauri::command]
async fn list_asset_folders(
    project_root: String,
    config: Option<ScanConfig>,
) -> Result<Vec<AssetFolderInfo>, String> {
    tokio::task::spawn_blocking(move || {
        let root_path = PathBuf::from(&project_root);
        validate_safe_path(&root_path).map_err(|e| e.to_string())?;
        let cfg = config.unwrap_or_default();
        let assets = scan_directory(&root_path, &cfg).map_err(|e| e.to_string())?;
        let mut map: HashMap<String, (usize, u64)> = HashMap::new();
        for asset in assets {
            let Some(parent) = asset.relative_path.parent() else {
                continue;
            };
            let rel_str = parent.to_string_lossy().trim_matches(['\\', '/']).to_string();
            if rel_str.is_empty() {
                continue;
            }
            let entry = map.entry(rel_str).or_insert((0, 0));
            entry.0 += 1;
            entry.1 = entry.1.saturating_add(asset.size_bytes);
        }
        let mut out: Vec<AssetFolderInfo> = map
            .into_iter()
            .map(|(relative_dir, (file_count, total_bytes))| {
                let full_dir = root_path.join(&relative_dir);
                let is_junction = is_dir_reparse_point(&full_dir);
                AssetFolderInfo {
                    relative_dir,
                    file_count,
                    total_bytes,
                    is_junction,
                }
            })
            .collect();
        out.sort_by(|a, b| {
            b.total_bytes
                .cmp(&a.total_bytes)
                .then_with(|| a.relative_dir.cmp(&b.relative_dir))
        });
        Ok(out)
    })
    .await
    .map_err(|e| format!("list_asset_folders task failed: {e}"))?
}

#[tauri::command]
async fn boost_folder_junction(
    state: State<'_, AppState>,
    project_root: String,
    relative_dir: String,
    ssd_cache_root: String,
    quota_bytes: Option<u64>,
) -> Result<u64, String> {
    let op_guard = ProjectOpGuard::try_acquire(&state.active_project_ops, &project_root, "boost")?;
    tokio::task::spawn_blocking(move || {
        let _guard = op_guard;
        let root_path = PathBuf::from(&project_root);
        let cache_base = PathBuf::from(&ssd_cache_root);
        let rel_path = PathBuf::from(&relative_dir);
        validate_safe_path(&root_path).map_err(|e| e.to_string())?;
        validate_safe_path(&cache_base).map_err(|e| e.to_string())?;
        if rel_path.as_os_str().is_empty()
            || rel_path.is_absolute()
            || rel_path.components().any(|c| {
                matches!(c, std::path::Component::ParentDir | std::path::Component::Prefix(_))
            })
        {
            return Err("Invalid relative directory path".to_string());
        }
        let src_dir = root_path.join(&rel_path);
        validate_safe_path(&src_dir).map_err(|e| e.to_string())?;
        if is_blacklisted(&src_dir, &ScanConfig::default()) {
            return Err("Directory is blacklisted for safety".to_string());
        }
        if is_dir_reparse_point(&src_dir) {
            return Err("Directory is already a junction/reparse point".to_string());
        }
        if !src_dir.is_dir() {
            return Err(format!("Source directory does not exist: {}", src_dir.display()));
        }

        let (src_files, src_bytes) = count_dir_files_and_bytes(&src_dir)?;
        let ssd_avail = available_disk_bytes_for_path(&cache_base);
        if ssd_avail < MIN_SSD_FREE_SPACE_BYTES.saturating_add(src_bytes) {
            return Err("Stopped by 15 GB minimum Windows free-space guardrail on SSD".to_string());
        }
        let journal = JournalDb::open(&journal_path()).map_err(|e| e.to_string())?;
        let current_used = journal.total_boosted_bytes().unwrap_or(0);
        let quota_limit = quota_bytes.unwrap_or(50 * 1024 * 1024 * 1024);
        if src_bytes > quota_limit.saturating_sub(current_used) {
            return Err("Directory exceeds remaining SSD cache quota".to_string());
        }

        let dst_dir = per_game_cache_root(&cache_base, &root_path)
            .join("__junctions")
            .join(&rel_path);
        validate_safe_path(&dst_dir).map_err(|e| e.to_string())?;
        if dst_dir.exists() {
            return Err(format!("Target cache directory already exists: {}", dst_dir.display()));
        }

        let (copied_files, copied_bytes) = copy_dir_all_verified(&src_dir, &dst_dir)?;
        if copied_files != src_files || copied_bytes != src_bytes {
            let _ = std::fs::remove_dir_all(&dst_dir);
        let game_cache_root = per_game_cache_root(&cache_base, &root_path);
        let mut cur_parent = dst_dir.parent();
        while let Some(p) = cur_parent {
            if std::fs::remove_dir(p).is_err() || p == game_cache_root {
                break;
            }
            cur_parent = p.parent();
        }
            return Err("Copied directory verification failed (count/size mismatch)".to_string());
        }

        let bak_dir = src_dir.with_file_name(format!(
            "{}.tier_bak",
            src_dir.file_name().unwrap_or_default().to_string_lossy()
        ));
        if let Err(e) = std::fs::rename(&src_dir, &bak_dir) {
            let _ = std::fs::remove_dir_all(&dst_dir);
        let game_cache_root = per_game_cache_root(&cache_base, &root_path);
        let mut cur_parent = dst_dir.parent();
        while let Some(p) = cur_parent {
            if std::fs::remove_dir(p).is_err() || p == game_cache_root {
                break;
            }
            cur_parent = p.parent();
        }
            return Err(format!("Failed to rename original directory (is game open?): {e}"));
        }

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let status = Command::new("cmd.exe")
                .args([
                    "/C",
                    "mklink",
                    "/J",
                    &src_dir.to_string_lossy(),
                    &dst_dir.to_string_lossy(),
                ])
                .creation_flags(0x0800_0000)
                .status();
            match status {
                Ok(st) if st.success() => {
                    if std::fs::read_dir(&src_dir).is_err() {
                        let _ = std::fs::remove_dir(&src_dir);
                        let _ = std::fs::rename(&bak_dir, &src_dir);
                        let _ = std::fs::remove_dir_all(&dst_dir);
        let game_cache_root = per_game_cache_root(&cache_base, &root_path);
        let mut cur_parent = dst_dir.parent();
        while let Some(p) = cur_parent {
            if std::fs::remove_dir(p).is_err() || p == game_cache_root {
                break;
            }
            cur_parent = p.parent();
        }
                        return Err("Created junction is not readable; rolled back safely".to_string());
                    }
                    let _ = std::fs::remove_dir_all(&bak_dir);
                }
                _ => {
                    let _ = std::fs::rename(&bak_dir, &src_dir);
                    let _ = std::fs::remove_dir_all(&dst_dir);
        let game_cache_root = per_game_cache_root(&cache_base, &root_path);
        let mut cur_parent = dst_dir.parent();
        while let Some(p) = cur_parent {
            if std::fs::remove_dir(p).is_err() || p == game_cache_root {
                break;
            }
            cur_parent = p.parent();
        }
                    return Err("mklink /J failed; rolled back original directory safely".to_string());
                }
            }
        }
        #[cfg(not(windows))]
        {
            let _ = std::fs::rename(&bak_dir, &src_dir);
            let _ = std::fs::remove_dir_all(&dst_dir);
        let game_cache_root = per_game_cache_root(&cache_base, &root_path);
        let mut cur_parent = dst_dir.parent();
        while let Some(p) = cur_parent {
            if std::fs::remove_dir(p).is_err() || p == game_cache_root {
                break;
            }
            cur_parent = p.parent();
        }
            return Err("Directory Junction is only supported on Windows".to_string());
        }

        append_log(
            "INFO",
            &format!(
                "boost_folder_junction '{}' -> '{}' ({} files, {} bytes)",
                src_dir.display(),
                dst_dir.display(),
                copied_files,
                copied_bytes
            ),
        );
        Ok(copied_bytes)
    })
    .await
    .map_err(|e| format!("boost_folder_junction task failed: {e}"))?
}

#[tauri::command]
async fn restore_folder_junction(
    state: State<'_, AppState>,
    project_root: String,
    relative_dir: String,
    ssd_cache_root: String,
) -> Result<u64, String> {
    let op_guard = ProjectOpGuard::try_acquire(&state.active_project_ops, &project_root, "restore")?;
    tokio::task::spawn_blocking(move || {
        let _guard = op_guard;
        let root_path = PathBuf::from(&project_root);
        let cache_base = PathBuf::from(&ssd_cache_root);
        let rel_path = PathBuf::from(&relative_dir);
        validate_safe_path(&root_path).map_err(|e| e.to_string())?;
        validate_safe_path(&cache_base).map_err(|e| e.to_string())?;
        if rel_path.as_os_str().is_empty()
            || rel_path.is_absolute()
            || rel_path.components().any(|c| {
                matches!(c, std::path::Component::ParentDir | std::path::Component::Prefix(_))
            })
        {
            return Err("Invalid relative directory path".to_string());
        }

        let src_dir = root_path.join(&rel_path);
        let dst_dir = per_game_cache_root(&cache_base, &root_path)
            .join("__junctions")
            .join(&rel_path);
        validate_safe_path(&src_dir).map_err(|e| e.to_string())?;
        validate_safe_path(&dst_dir).map_err(|e| e.to_string())?;

        if !is_dir_reparse_point(&src_dir) {
            return Err("Directory is not a junction/reparse point".to_string());
        }
        if !dst_dir.is_dir() {
            return Err(format!("Cached SSD directory not found: {}", dst_dir.display()));
        }

        let (ssd_files, ssd_bytes) = count_dir_files_and_bytes(&dst_dir)?;
        let restore_tmp = src_dir.with_file_name(format!(
            "{}.tier_restore",
            src_dir.file_name().unwrap_or_default().to_string_lossy()
        ));
        if restore_tmp.exists() {
            let _ = std::fs::remove_dir_all(&restore_tmp);
        }
        let (copied_files, copied_bytes) = copy_dir_all_verified(&dst_dir, &restore_tmp)?;
        if copied_files != ssd_files || copied_bytes != ssd_bytes {
            let _ = std::fs::remove_dir_all(&restore_tmp);
            return Err("Restore copy verification failed (count/size mismatch)".to_string());
        }

        std::fs::remove_dir(&src_dir)
            .map_err(|e| format!("Failed to remove junction point: {e}"))?;
        if let Err(e) = std::fs::rename(&restore_tmp, &src_dir) {
            return Err(format!(
                "Junction removed but rename failed (data safe at {}): {e}",
                restore_tmp.display()
            ));
        }
        let _ = std::fs::remove_dir_all(&dst_dir);
        let game_cache_root = per_game_cache_root(&cache_base, &root_path);
        let mut cur_parent = dst_dir.parent();
        while let Some(p) = cur_parent {
            if std::fs::remove_dir(p).is_err() || p == game_cache_root {
                break;
            }
            cur_parent = p.parent();
        }

        append_log(
            "INFO",
            &format!(
                "restore_folder_junction '{}' <- '{}' ({} files, {} bytes)",
                src_dir.display(),
                dst_dir.display(),
                copied_files,
                copied_bytes
            ),
        );
        Ok(copied_bytes)
    })
    .await
    .map_err(|e| format!("restore_folder_junction task failed: {e}"))?
}

#[tauri::command]
async fn open_folder(path: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let dir = PathBuf::from(&path);
        validate_safe_path(&dir).map_err(|e| e.to_string())?;
        if !dir.exists() {
            return Err(format!("Folder does not exist yet: {}", dir.display()));
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            std::process::Command::new("explorer.exe")
                .arg(&dir)
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
                .map_err(|e| format!("Failed to open Explorer: {e}"))?;
        }
        Ok(())
    })
    .await
    .map_err(|e| format!("open_folder task failed: {e}"))?
}

#[tauri::command]
fn cancel_project_operation(state: State<'_, AppState>, project_root: String) -> Result<(), String> {
    let key = normalize_project_op_key(&project_root);
    if let Ok(mut guard) = state.cancel_project_ops.lock() {
        guard.insert(key);
    }
    append_log(
        "INFO",
        &format!("Cancellation requested for project '{}'", project_root),
    );
    Ok(())
}

#[tauri::command]
async fn boost_project(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    project_root: String,
    ssd_cache_root: String,
    config: Option<ScanConfig>,
    quota_bytes: Option<u64>,
) -> Result<BoostProjectResult, String> {
    let op_guard = ProjectOpGuard::try_acquire(&state.active_project_ops, &project_root, "boost")?;
    let cancel_ops = Arc::clone(&state.cancel_project_ops);
    tokio::task::spawn_blocking(move || {
        let _op_guard = op_guard;
        execute_boost_project(
            &app,
            project_root,
            ssd_cache_root,
            config,
            quota_bytes,
            Some(&cancel_ops),
        )
    })
    .await
    .map_err(|e| format!("boost task failed: {e}"))?
}

fn dir_size_recursive(dir: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in rd.flatten() {
        let p = entry.path();
        if let Ok(meta) = entry.metadata() {
            if meta.is_file() {
                total = total.saturating_add(meta.len());
            } else if meta.is_dir() {
                total = total.saturating_add(dir_size_recursive(&p));
            }
        }
    }
    total
}

fn cleanup_orphaned_ssd_cache(project_root: &Path, ssd_cache_dir: &Path) -> Result<u64, String> {
    // Safety guardrail: never delete SSD cache while the original HDD game folder still exists.
    if project_root.exists() {
        return Ok(0);
    }
    let game_cache_root = per_game_cache_root(ssd_cache_dir, project_root);
    if !game_cache_root.exists() {
        return Ok(0);
    }
    validate_safe_path(&game_cache_root).map_err(|e| e.to_string())?;
    let cleaned_bytes = dir_size_recursive(&game_cache_root);
    std::fs::remove_dir_all(&game_cache_root)
        .map_err(|e| format!("Failed to remove orphaned SSD cache '{}': {e}", game_cache_root.display()))?;
    append_log(
        "INFO",
        &format!(
            "cleanup_orphaned_ssd_cache: removed '{}' ({} bytes)",
            game_cache_root.display(),
            cleaned_bytes
        ),
    );
    Ok(cleaned_bytes)
}

#[tauri::command]
async fn cleanup_uninstalled_project_cache(
    project_root: String,
    ssd_cache_dir: String,
) -> Result<u64, String> {
    tokio::task::spawn_blocking(move || {
        let root_path = PathBuf::from(&project_root);
        let cache_base = PathBuf::from(&ssd_cache_dir);
        validate_safe_path(&root_path).map_err(|e| e.to_string())?;
        validate_safe_path(&cache_base).map_err(|e| e.to_string())?;
        cleanup_orphaned_ssd_cache(&root_path, &cache_base)
    })
    .await
    .map_err(|e| format!("cleanup task failed: {e}"))?
}

#[tauri::command]
async fn restore_project(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    project_root: String,
    ssd_cache_root: String,
    config: Option<ScanConfig>,
) -> Result<usize, String> {
    let op_guard = ProjectOpGuard::try_acquire(&state.active_project_ops, &project_root, "restore")?;
    let cancel_ops = Arc::clone(&state.cancel_project_ops);
    tokio::task::spawn_blocking(move || {
        let _op_guard = op_guard;
        let op_key = normalize_project_op_key(&project_root);
        clear_project_cancelled(Some(&cancel_ops), &op_key);
        let root_path = PathBuf::from(&project_root);
        let cache_base = PathBuf::from(&ssd_cache_root);
        validate_safe_path(&root_path).map_err(|e| e.to_string())?;
        validate_safe_path(&cache_base).map_err(|e| e.to_string())?;
        if !root_path.exists() {
            let _ = cleanup_orphaned_ssd_cache(&root_path, &cache_base)?;
            return Ok(0);
        }
        let game_cache_root = per_game_cache_root(&cache_base, &root_path);
        let cfg = config.unwrap_or_default();
        let assets = scan_directory(&root_path, &cfg).map_err(|e| e.to_string())?;
        let total_files = assets.len();
        let total_bytes: u64 = assets.iter().map(|a| a.size_bytes).sum();
        let started = Instant::now();

        let mut restored_count = 0usize;
        let mut bytes_done = 0u64;
        let mut fallback_journal: Option<JournalDb> = None;

        for (idx, asset) in assets.into_iter().enumerate() {
            if is_project_cancelled(Some(&cancel_ops), &op_key) {
                append_log(
                    "INFO",
                    &format!(
                        "restore_project '{}' cancelled by user after {} file(s)",
                        project_root, restored_count
                    ),
                );
                break;
            }
            emit_progress(
                &app,
                &project_root,
                &asset.relative_path,
                idx + 1,
                total_files,
                bytes_done,
                total_bytes,
                started,
            );

            let per_game_ssd_path = game_cache_root.join(&asset.relative_path);
            let legacy_ssd_path = cache_base.join(&asset.relative_path);
            let ssd_path = if per_game_ssd_path.exists() {
                per_game_ssd_path
            } else {
                legacy_ssd_path
            };
            let req = IpcRequest::RestoreFile {
                source_path: asset.path.clone(),
                target_path: ssd_path.clone(),
            };

            if send_ipc_request(&req).is_ok() {
                restored_count += 1;
            } else if ssd_path.exists() {
                if fallback_journal.is_none() {
                    fallback_journal =
                        Some(JournalDb::open(&journal_path()).map_err(|e| e.to_string())?);
                }
                if let Some(ref journal) = fallback_journal {
                    restore_file(journal, &asset.path, &ssd_path).map_err(|e| e.to_string())?;
                    restored_count += 1;
                }
            }

            bytes_done += asset.size_bytes;
            emit_progress(
                &app,
                &project_root,
                &asset.relative_path,
                idx + 1,
                total_files,
                bytes_done,
                total_bytes,
                started,
            );
        }

        clear_project_cancelled(Some(&cancel_ops), &op_key);
        append_log(
            "INFO",
            &format!("restore_project '{}': restored_count={}", project_root, restored_count),
        );
        Ok(restored_count)
    })
    .await
    .map_err(|e| format!("restore task failed: {e}"))?
}

#[tauri::command]
async fn compress_project(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    project_root: String,
    algo: CompressionAlgo,
    config: Option<ScanConfig>,
) -> Result<CompressProjectResult, String> {
    let op_guard =
        ProjectOpGuard::try_acquire(&state.active_project_ops, &project_root, "compress")?;
    let cancel_ops = Arc::clone(&state.cancel_project_ops);
    tokio::task::spawn_blocking(move || {
        let _op_guard = op_guard;
        let op_key = normalize_project_op_key(&project_root);
        clear_project_cancelled(Some(&cancel_ops), &op_key);
        let root_path = PathBuf::from(&project_root);
        validate_safe_path(&root_path).map_err(|e| e.to_string())?;
        let cfg = config.unwrap_or_default();
        let assets = scan_directory(&root_path, &cfg).map_err(|e| e.to_string())?;

        let Some(algo_arg) = algo.as_compact_arg() else {
            return Ok(CompressProjectResult {
                compressed_count: 0,
                original_bytes: 0,
                compressed_bytes: 0,
                saved_bytes: 0,
            });
        };

        let total_files = assets.len();
        let total_bytes: u64 = assets.iter().map(|a| a.size_bytes).sum();
        let started = Instant::now();
        let mut bytes_done = 0u64;
        let mut compressed_count = 0usize;
        let mut original_bytes = 0u64;
        let mut compressed_bytes = 0u64;

        for (idx, asset) in assets.into_iter().enumerate() {
            if is_project_cancelled(Some(&cancel_ops), &op_key) {
                append_log(
                    "INFO",
                    &format!(
                        "compress_project '{}' cancelled by user after {} file(s)",
                        project_root, compressed_count
                    ),
                );
                break;
            }
            if is_blacklisted(&asset.path, &cfg) {
                continue;
            }

            emit_progress(
                &app,
                &project_root,
                &asset.relative_path,
                idx + 1,
                total_files,
                bytes_done,
                total_bytes,
                started,
            );

            let req = IpcRequest::CompressFile {
                path: asset.path.clone(),
                algo,
            };
            if send_ipc_request(&req).is_ok() {
                compressed_count += 1;
            } else {
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    let mut child = Command::new("compact.exe")
                        .arg("/C")
                        .arg(format!("/EXE:{algo_arg}"))
                        .arg(&asset.path)
                        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
                        .spawn()
                        .map_err(|e| format!("failed to run compact.exe: {e}"))?;
                    let mut was_cancelled = false;
                    let status = loop {
                        if is_project_cancelled(Some(&cancel_ops), &op_key) {
                            let _ = child.kill();
                            let _ = child.wait();
                            was_cancelled = true;
                            break None;
                        }
                        match child.try_wait() {
                            Ok(Some(st)) => break Some(st),
                            Ok(None) => std::thread::sleep(Duration::from_millis(150)),
                            Err(e) => return Err(format!("compact.exe wait failed: {e}")),
                        }
                    };
                    if was_cancelled {
                        append_log(
                            "INFO",
                            &format!(
                                "compress_project '{}' cancelled mid-file after {} file(s)",
                                project_root, compressed_count
                            ),
                        );
                        break;
                    }
                    if let Some(st) = status {
                        if !st.success() {
                            return Err(format!(
                                "compact.exe failed for {} with exit status {st}",
                                asset.path.display()
                            ));
                        }
                    }
                    compressed_count += 1;
                }

                #[cfg(not(windows))]
                {
                    let _ = algo_arg;
                    return Err(
                        "Windows transparent compression is only supported on Windows".to_string(),
                    );
                }
            }

            bytes_done = bytes_done.saturating_add(asset.size_bytes);
            original_bytes = original_bytes.saturating_add(asset.size_bytes);
            let actual_compressed =
                get_compressed_file_size_win(&asset.path).unwrap_or(asset.size_bytes);
            compressed_bytes = compressed_bytes.saturating_add(actual_compressed);
            emit_progress(
                &app,
                &project_root,
                &asset.relative_path,
                idx + 1,
                total_files,
                bytes_done,
                total_bytes,
                started,
            );
        }
        clear_project_cancelled(Some(&cancel_ops), &op_key);

        let saved_bytes = original_bytes.saturating_sub(compressed_bytes);
        append_log(
            "INFO",
            &format!(
                "compress_project '{}' ({:?}): compressed_count={} saved_bytes={}",
                project_root, algo, compressed_count, saved_bytes
            ),
        );
        Ok(CompressProjectResult {
            compressed_count,
            original_bytes,
            compressed_bytes,
            saved_bytes,
        })
    })
    .await
    .map_err(|e| format!("compress task failed: {e}"))?
}

#[tauri::command]
fn get_ramdisk_status() -> Result<RamDiskStatus, String> {
    if let Ok(IpcResponse::RamDiskStatus(status)) =
        send_ipc_request(&IpcRequest::GetRamDiskStatus)
    {
        return Ok(status);
    }

    let sys = System::new_with_specifics(
        RefreshKind::nothing().with_memory(MemoryRefreshKind::everything()),
    );
    let system_ram_mb = sys.total_memory() / (1024 * 1024);
    let eligible = system_ram_mb >= 16 * 1024;
    let max_allowed_mb = (system_ram_mb * 15) / 100;

    Ok(RamDiskStatus {
        mounted: false,
        mount_point: None,
        size_mb: 0,
        used_mb: 0,
        system_ram_mb,
        max_allowed_mb,
        eligible,
        last_synced_at: None,
    })
}

#[tauri::command]
fn mount_ramdisk(state: State<'_, AppState>, config: RamDiskConfig) -> Result<RamDiskStatus, String> {
    validate_safe_path(&config.mount_point)
        .and_then(|_| validate_safe_path(&config.backup_dir))
        .and_then(|_| validate_safe_path(&config.target_shader_dir))
        .map_err(|e| e.to_string())?;
    let mp = config.mount_point.clone();
    let bd = config.backup_dir.clone();
    match send_ipc_request(&IpcRequest::MountRamDisk(config))? {
        IpcResponse::RamDiskStatus(status) => {
            if status.mounted {
                if let Ok(mut guard) = state.active_ramdisk_backup.lock() {
                    *guard = Some((mp, bd));
                }
            }
            Ok(status)
        }
        other => Err(format!("unexpected IPC response: {other:?}")),
    }
}

#[tauri::command]
fn unmount_ramdisk(
    state: State<'_, AppState>,
    mount_point: String,
    backup_dir: Option<String>,
) -> Result<RamDiskStatus, String> {
    let mp = PathBuf::from(mount_point);
    validate_safe_path(&mp).map_err(|e| e.to_string())?;
    let bd = match backup_dir {
        Some(b) => {
            let p = PathBuf::from(b);
            validate_safe_path(&p).map_err(|e| e.to_string())?;
            Some(p)
        }
        None => None,
    };
    let req = IpcRequest::UnmountRamDisk {
        mount_point: mp,
        backup_dir: bd,
    };
    match send_ipc_request(&req)? {
        IpcResponse::RamDiskStatus(status) => {
            if !status.mounted {
                if let Ok(mut guard) = state.active_ramdisk_backup.lock() {
                    *guard = None;
                }
            }
            Ok(status)
        }
        other => Err(format!("unexpected IPC response: {other:?}")),
    }
}

#[tauri::command]
fn sync_ramdisk(mount_point: String, backup_dir: String) -> Result<RamDiskStatus, String> {
    let mp = PathBuf::from(mount_point);
    let bd = PathBuf::from(backup_dir);
    validate_safe_path(&mp)
        .and_then(|_| validate_safe_path(&bd))
        .map_err(|e| e.to_string())?;
    let req = IpcRequest::SyncRamDisk {
        mount_point: mp,
        backup_dir: bd,
    };
    match send_ipc_request(&req)? {
        IpcResponse::RamDiskStatus(status) => Ok(status),
        other => Err(format!("unexpected IPC response: {other:?}")),
    }
}

#[tauri::command]
fn open_developer_settings() -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        Command::new("cmd.exe")
            .args(["/C", "start", "ms-settings:developers"])
            .creation_flags(0x0800_0000)
            .spawn()
            .map_err(|e| format!("failed to open Windows Developer Settings: {e}"))?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        Err("Windows Developer Settings is only available on Windows".to_string())
    }
}

#[tauri::command]
fn discover_installed_games() -> Vec<DiscoveredGame> {
    use std::collections::HashSet;

    let mut games: Vec<DiscoveredGame> = Vec::new();
    let mut seen_paths: HashSet<String> = HashSet::new();
    let mut steam_roots: Vec<PathBuf> = Vec::new();

    // 1. Parse Steam libraryfolders.vdf if present
    let default_vdf = PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\libraryfolders.vdf");
    if let Ok(content) = std::fs::read_to_string(&default_vdf) {
        for line in content.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("\"path\"") {
                let val = rest.trim().trim_matches('"').replace("\\\\", "\\");
                if !val.is_empty() {
                    steam_roots.push(PathBuf::from(val));
                }
            }
        }
    }

    // Also probe common SteamLibrary locations across all mounted drives
    let disks = Disks::new_with_refreshed_list();
    for disk in disks.list() {
        let mount = disk.mount_point();
        steam_roots.push(mount.join("SteamLibrary"));
        steam_roots.push(mount.join("Steam"));
        steam_roots.push(mount.join(r"Program Files (x86)\Steam"));
    }

    let mut seen_steam_common: HashSet<String> = HashSet::new();
    for root in steam_roots {
        let common = root.join("steamapps").join("common");
        let key = common.to_string_lossy().to_ascii_lowercase();
        if !seen_steam_common.insert(key) || !common.is_dir() {
            continue;
        }
        if let Ok(entries) = std::fs::read_dir(&common) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_dir() {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.eq_ignore_ascii_case("Steamworks Shared")
                    || name.eq_ignore_ascii_case("Steam Controller Configs")
                {
                    continue;
                }
                let path_str = path.to_string_lossy().into_owned();
                if seen_paths.insert(path_str.to_ascii_lowercase()) {
                    games.push(DiscoveredGame {
                        name,
                        root_path: path_str,
                        launcher: "Steam".to_string(),
                    });
                }
            }
        }
    }

    // 2. Scan Epic Games manifests
    let epic_manifests = PathBuf::from(r"C:\ProgramData\Epic\EpicGamesLauncher\Data\Manifests");
    if epic_manifests.is_dir() {
        if let Ok(entries) = std::fs::read_dir(&epic_manifests) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) != Some("item") {
                    continue;
                }
                if let Ok(raw) = std::fs::read_to_string(&path) {
                    if let Ok(json) = serde_json::from_str::<serde_json::Value>(&raw) {
                        let name = json.get("DisplayName").and_then(|v| v.as_str());
                        let loc = json.get("InstallLocation").and_then(|v| v.as_str());
                        if let (Some(name), Some(loc)) = (name, loc) {
                            let loc_path = PathBuf::from(loc);
                            if loc_path.is_dir() && seen_paths.insert(loc.to_ascii_lowercase()) {
                                games.push(DiscoveredGame {
                                    name: name.to_string(),
                                    root_path: loc.to_string(),
                                    launcher: "Epic Games".to_string(),
                                });
                            }
                        }
                    }
                }
            }
        }
    }

    games.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
    games
}

#[cfg(windows)]
fn query_windows_drive_hardware() -> std::collections::HashMap<String, (String, String, String)> {
    use std::collections::HashMap;
    use std::os::windows::process::CommandExt;

    let mut map = HashMap::new();
    let ps_script = r#"
$phys = @{}; Get-PhysicalDisk | ForEach-Object { $phys[$_.DeviceId] = $_ }
Get-Partition | Where-Object { $_.DriveLetter } | ForEach-Object {
  $d = Get-Disk -Number $_.DiskNumber -ErrorAction SilentlyContinue
  $p = $phys["$($_.DiskNumber)"]
  [PSCustomObject]@{
    letter = "$($_.DriveLetter):"
    media  = if ($p -and $p.MediaType) { "$($p.MediaType)" } else { "Unspecified" }
    bus    = if ($d -and $d.BusType) { "$($d.BusType)" } elseif ($p -and $p.BusType) { "$($p.BusType)" } else { "Unknown" }
    model  = if ($d -and $d.FriendlyName) { "$($d.FriendlyName)" } else { "" }
  }
} | ConvertTo-Json -Compress
"#;

    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", ps_script])
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .output();

    if let Ok(out) = output {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(text.trim()) {
                let items = match val {
                    serde_json::Value::Array(arr) => arr,
                    obj @ serde_json::Value::Object(_) => vec![obj],
                    _ => Vec::new(),
                };
                for item in items {
                    if let Some(letter) = item.get("letter").and_then(|v| v.as_str()) {
                        let media = item
                            .get("media")
                            .and_then(|v| v.as_str())
                            .unwrap_or("Unspecified")
                            .to_string();
                        let bus = item
                            .get("bus")
                            .and_then(|v| v.as_str())
                            .unwrap_or("Unknown")
                            .to_string();
                        let model = item
                            .get("model")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        map.insert(letter.to_ascii_uppercase(), (media, bus, model));
                    }
                }
            }
        }
    }
    map
}

#[cfg(not(windows))]
fn query_windows_drive_hardware() -> std::collections::HashMap<String, (String, String, String)> {
    std::collections::HashMap::new()
}

type DriveHwMap = std::collections::HashMap<String, (String, String, String)>;

fn cached_drive_hardware(mounted_letters: &[String], force_rescan: bool) -> DriveHwMap {
    static DRIVE_HW_CACHE: Mutex<Option<(Vec<String>, DriveHwMap)>> = Mutex::new(None);
    if !force_rescan {
        if let Ok(guard) = DRIVE_HW_CACHE.lock() {
            if let Some((ref cached_letters, ref cached_map)) = *guard {
                if cached_letters.as_slice() == mounted_letters {
                    return cached_map.clone();
                }
            }
        }
    }
    let fresh = query_windows_drive_hardware();
    if let Ok(mut guard) = DRIVE_HW_CACHE.lock() {
        *guard = Some((mounted_letters.to_vec(), fresh.clone()));
    }
    fresh
}

#[tauri::command]
async fn get_storage_drives(force_rescan: Option<bool>) -> Result<Vec<StorageDriveInfo>, String> {
    let rescan = force_rescan.unwrap_or(false);
    tokio::task::spawn_blocking(move || {
        let disks = Disks::new_with_refreshed_list();
        let mut mounted_letters: Vec<String> = disks
            .list()
            .iter()
            .filter(|d| d.total_space() > 0)
            .map(|d| {
                d.mount_point()
                    .to_string_lossy()
                    .chars()
                    .take(2)
                    .collect::<String>()
                    .to_ascii_uppercase()
            })
            .collect();
        mounted_letters.sort();
        mounted_letters.dedup();

        let hw_map = cached_drive_hardware(&mounted_letters, rescan);
        let mut out = Vec::new();

        for disk in disks.list() {
            if disk.total_space() == 0 {
                continue;
            }
            let mount_point = disk.mount_point().to_string_lossy().into_owned();
            let letter_key = mount_point.chars().take(2).collect::<String>().to_ascii_uppercase();

            let fallback_kind = match disk.kind() {
                DiskKind::SSD => "SSD",
                DiskKind::HDD => "HDD",
                DiskKind::Unknown(_) => "Unknown",
            };

            let (kind, bus_type, model) = if let Some((media, bus, model)) = hw_map.get(&letter_key) {
                let resolved_kind = if media.eq_ignore_ascii_case("SSD") {
                    "SSD".to_string()
                } else if media.eq_ignore_ascii_case("HDD") {
                    "HDD".to_string()
                } else if bus.eq_ignore_ascii_case("NVMe") {
                    "SSD".to_string()
                } else {
                    fallback_kind.to_string()
                };
                (resolved_kind, bus.clone(), model.clone())
            } else {
                (fallback_kind.to_string(), "Unknown".to_string(), String::new())
            };

            let bus_upper = bus_type.to_ascii_uppercase();
            let is_usb = bus_upper.contains("USB");
            let is_nvme = bus_upper.contains("NVME");
            let is_sata =
                bus_upper.contains("SATA") || bus_upper.contains("ATA") || bus_upper.contains("RAID");

            let hardware_label = match (kind.as_str(), is_nvme, is_usb, is_sata) {
                ("SSD", true, _, _) => "NVMe SSD".to_string(),
                ("SSD", _, true, _) => "USB SSD".to_string(),
                ("SSD", _, _, true) => "SATA SSD".to_string(),
                ("SSD", _, _, _) => format!("{bus_type} SSD"),
                ("HDD", _, true, _) => "USB HDD".to_string(),
                ("HDD", _, _, true) => "SATA HDD".to_string(),
                ("HDD", _, _, _) => "HDD".to_string(),
                (_, _, true, _) => "USB Drive".to_string(),
                _ => format!("{bus_type} Drive"),
            };

            let speed_tier = match (kind.as_str(), is_nvme, is_usb) {
                ("SSD", true, false) => 1,
                ("SSD", false, false) => 2,
                ("SSD", _, true) => 3,
                ("HDD", _, false) => 4,
                _ => 5,
            };

            out.push(StorageDriveInfo {
                name: disk.name().to_string_lossy().into_owned(),
                mount_point,
                kind,
                bus_type,
                hardware_label,
                model,
                speed_tier,
                file_system: disk.file_system().to_string_lossy().into_owned(),
                total_bytes: disk.total_space(),
                available_bytes: disk.available_space(),
            });
        }

        out.sort_by_key(|d| (d.speed_tier, d.mount_point.clone()));
        Ok(out)
    })
    .await
    .map_err(|e| format!("get_storage_drives task failed: {e}"))?
}

#[tauri::command]
async fn benchmark_drive(target_dir: String) -> Result<DriveBenchmarkResult, String> {
    tokio::task::spawn_blocking(move || {
        const BENCH_SIZE_MB: u64 = 64;
        const CHUNK_SIZE: usize = 1024 * 1024;
        const ALIGN: usize = 4096;
        let dir = PathBuf::from(&target_dir);
        validate_safe_path(&dir).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("failed to prepare benchmark directory {}: {e}", dir.display()))?;

        let temp_file = dir.join(format!("tierbolt_bench_{}.tmp", std::process::id()));

        struct BenchCleanupGuard {
            file: PathBuf,
            dir: PathBuf,
        }
        impl Drop for BenchCleanupGuard {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.file);
                if self.dir.file_name().and_then(|n| n.to_str()) == Some("TierBoltBench") {
                    let _ = std::fs::remove_dir(&self.dir);
                }
            }
        }
        let _cleanup_guard = BenchCleanupGuard {
            file: temp_file.clone(),
            dir: dir.clone(),
        };

        // 4096-byte aligned slice for FILE_FLAG_NO_BUFFERING on Windows
        let mut raw_write = vec![0x5Au8; CHUNK_SIZE + ALIGN];
        let write_offset = ALIGN - (raw_write.as_ptr() as usize % ALIGN);
        let write_buf = &mut raw_write[write_offset..write_offset + CHUNK_SIZE];
        write_buf.fill(0x5A);

        let write_start = Instant::now();
        {
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true).create(true).truncate(true);
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                // FILE_FLAG_NO_BUFFERING (0x20000000) | FILE_FLAG_WRITE_THROUGH (0x80000000)
                opts.custom_flags(0x2000_0000 | 0x8000_0000);
            }
            let mut file = opts
                .open(&temp_file)
                .map_err(|e| format!("failed to create benchmark file: {e}"))?;
            for _ in 0..BENCH_SIZE_MB {
                if let Err(e) = file.write_all(write_buf) {
                    let _ = std::fs::remove_file(&temp_file);
        if dir.file_name().and_then(|n| n.to_str()) == Some("TierBoltBench") {
            let _ = std::fs::remove_dir(&dir);
        }
                    return Err(format!("benchmark write error: {e}"));
                }
            }
            if let Err(e) = file.sync_all() {
                let _ = std::fs::remove_file(&temp_file);
        if dir.file_name().and_then(|n| n.to_str()) == Some("TierBoltBench") {
            let _ = std::fs::remove_dir(&dir);
        }
                return Err(format!("benchmark flush error: {e}"));
            }
        }
        let write_secs = write_start.elapsed().as_secs_f64().max(0.001);
        let write_mb_s = BENCH_SIZE_MB as f64 / write_secs;

        let mut raw_read = vec![0u8; CHUNK_SIZE + ALIGN];
        let read_offset = ALIGN - (raw_read.as_ptr() as usize % ALIGN);
        let read_buf = &mut raw_read[read_offset..read_offset + CHUNK_SIZE];

        let read_start = Instant::now();
        {
            let mut opts = std::fs::OpenOptions::new();
            opts.read(true);
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                // FILE_FLAG_NO_BUFFERING (0x20000000) bypasses Windows RAM Page Cache
                opts.custom_flags(0x2000_0000);
            }
            let mut file = opts
                .open(&temp_file)
                .map_err(|e| format!("failed to open benchmark file for read: {e}"))?;
            loop {
                match file.read(read_buf) {
                    Ok(0) => break,
                    Ok(_) => {}
                    Err(e) => {
                        let _ = std::fs::remove_file(&temp_file);
        if dir.file_name().and_then(|n| n.to_str()) == Some("TierBoltBench") {
            let _ = std::fs::remove_dir(&dir);
        }
                        return Err(format!("benchmark read error: {e}"));
                    }
                }
            }
        }
        let read_secs = read_start.elapsed().as_secs_f64().max(0.001);
        let read_mb_s = BENCH_SIZE_MB as f64 / read_secs;

        let _ = std::fs::remove_file(&temp_file);
        if dir.file_name().and_then(|n| n.to_str()) == Some("TierBoltBench") {
            let _ = std::fs::remove_dir(&dir);
        }

        append_log(
            "INFO",
            &format!(
                "benchmark_drive '{}': write={:.1} MB/s read={:.1} MB/s ({} MB)",
                target_dir, write_mb_s, read_mb_s, BENCH_SIZE_MB
            ),
        );

        Ok(DriveBenchmarkResult {
            path: target_dir,
            size_mb: BENCH_SIZE_MB,
            write_mb_s,
            read_mb_s,
        })
    })
    .await
    .map_err(|e| format!("benchmark task failed: {e}"))?
}

#[derive(Debug, Clone, Serialize)]
pub struct RecoveryStatusPayload {
    pub status: String,
    pub incomplete_found: usize,
    pub rolled_back: usize,
    pub completed: usize,
    pub last_checked_at: u64,
    pub sample_error_log: String,
}

#[tauri::command]
async fn get_recovery_status() -> Result<RecoveryStatusPayload, String> {
    tokio::task::spawn_blocking(move || {
        let symlink_ok = core_check_symlink_privilege();
        let journal = JournalDb::open(&journal_path()).map_err(|e| e.to_string())?;
        let incomplete = journal.list_incomplete().map_err(|e| e.to_string())?;
        let incomplete_found = incomplete.len();
        let status = if !symlink_ok {
            "warning"
        } else if incomplete_found > 0 {
            "recovered"
        } else {
            "clean"
        };
        let sample_error_log = if !symlink_ok {
            "CreateSymbolicLinkW failed with ERROR_PRIVILEGE_NOT_HELD (1314): Enable Windows Developer Mode or run tier-service.exe as Local System.".to_string()
        } else {
            format!("SQLite WAL journal verified: {incomplete_found} incomplete transaction(s).")
        };
        Ok(RecoveryStatusPayload {
            status: status.to_string(),
            incomplete_found,
            rolled_back: 0,
            completed: 0,
            last_checked_at: now_epoch_secs(),
            sample_error_log,
        })
    })
    .await
    .map_err(|e| format!("recovery status task failed: {e}"))?
}

fn is_allowed_ui_state_file(filename: &str) -> bool {
    matches!(
        filename,
        "projects.json" | "settings.json" | "activity.json" | "ignored.json"
    )
}

#[tauri::command]
fn load_ui_state(filename: String) -> Result<Option<String>, String> {
    if !is_allowed_ui_state_file(&filename) {
        return Err("invalid ui state filename".to_string());
    }
    let dir = journal_path()
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    let path = dir.join(filename);
    if !path.exists() {
        return Ok(None);
    }
    std::fs::read_to_string(&path)
        .map(Some)
        .map_err(|e| format!("failed to read ui state: {e}"))
}

#[tauri::command]
fn save_ui_state(filename: String, content: String) -> Result<(), String> {
    if !is_allowed_ui_state_file(&filename) {
        return Err("invalid ui state filename".to_string());
    }
    let dir = journal_path()
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(filename);
    std::fs::write(&path, content).map_err(|e| format!("failed to save ui state: {e}"))
}

#[cfg(windows)]
fn open_file_sequential(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_FLAG_SEQUENTIAL_SCAN: u32 = 0x0800_0000;
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_SEQUENTIAL_SCAN)
        .open(path)
        .or_else(|_| {
            std::fs::read_link(path).and_then(|target| {
                std::fs::OpenOptions::new()
                    .read(true)
                    .custom_flags(FILE_FLAG_SEQUENTIAL_SCAN)
                    .open(target)
            })
        })
}

#[cfg(not(windows))]
fn open_file_sequential(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::File::open(path).or_else(|_| std::fs::read_link(path).and_then(std::fs::File::open))
}

fn metadata_last_touched_secs(m: &std::fs::Metadata) -> u64 {
    let accessed = m
        .accessed()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let modified = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    accessed.max(modified)
}

fn file_last_touched_secs(path: &Path) -> u64 {
    std::fs::metadata(path)
        .ok()
        .map(|m| metadata_last_touched_secs(&m))
        .unwrap_or(0)
}

fn prewarm_priority_score(asset: &ScannedAsset, now_secs: u64) -> (u8, u64, u64) {
    let rel_lower = asset.relative_path.to_string_lossy().to_ascii_lowercase();
    let last_touched = file_last_touched_secs(&asset.path);
    let age_secs = now_secs.saturating_sub(last_touched);

    let is_startup_core = rel_lower.contains("pakchunk0")
        || rel_lower.contains("global")
        || rel_lower.contains("startup")
        || rel_lower.contains("shader")
        || rel_lower.contains("pipeline")
        || rel_lower.contains("persistent")
        || rel_lower.contains("boot")
        || rel_lower.contains("common")
        || rel_lower.contains("init");
    if is_startup_core {
        return (3, last_touched, asset.size_bytes);
    }
    // Hot files touched within the last 24 hours.
    if last_touched > 0 && age_secs <= 86_400 {
        return (2, last_touched, asset.size_bytes);
    }
    let is_streaming_or_ui = rel_lower.contains("streaming")
        || rel_lower.contains("texture")
        || rel_lower.contains("world")
        || rel_lower.contains("map")
        || rel_lower.contains("level")
        || rel_lower.contains("character")
        || rel_lower.contains("ui");
    if (last_touched > 0 && age_secs <= 7 * 86_400) || is_streaming_or_ui {
        return (1, last_touched, asset.size_bytes);
    }
    (0, last_touched, asset.size_bytes)
}

fn collect_shader_files_recursive(
    dir: &Path,
    depth: usize,
    max_depth: usize,
    max_file_bytes: u64,
    out: &mut Vec<(u64, PathBuf)>,
) {
    if depth > max_depth {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            collect_shader_files_recursive(&p, depth + 1, max_depth, max_file_bytes, out);
        } else if meta.is_file() && meta.len() > 0 && meta.len() <= max_file_bytes {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            let is_game_shader = name.ends_with(".ushaderprecache")
                || name.ends_with(".upipelinecache")
                || name.ends_with(".dxil")
                || ((name.contains("shader") || name.contains("pipeline"))
                    && (name.ends_with(".cache")
                        || name.ends_with(".bin")
                        || name.ends_with(".toc")
                        || name.ends_with(".pso")));
            if is_game_shader {
                let touched = metadata_last_touched_secs(&meta);
                out.push((touched, p));
            }
        }
    }
}

fn collect_recent_gpu_cache_files(
    dir: &Path,
    now_secs: u64,
    max_age_secs: u64,
    max_file_bytes: u64,
    out: &mut Vec<(u64, PathBuf)>,
) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            let Ok(sub) = std::fs::read_dir(&p) else {
                continue;
            };
            for s in sub.flatten() {
                let sp = s.path();
                if let Ok(smeta) = s.metadata() {
                    if smeta.is_file() && smeta.len() > 0 && smeta.len() <= max_file_bytes {
                        let modified = smeta
                            .modified()
                            .ok()
                            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                            .map(|d| d.as_secs())
                            .unwrap_or(0);
                        if modified > 0 && now_secs.saturating_sub(modified) <= max_age_secs {
                            out.push((modified, sp));
                        }
                    }
                }
            }
        } else if meta.is_file() && meta.len() > 0 && meta.len() <= max_file_bytes {
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            if modified > 0 && now_secs.saturating_sub(modified) <= max_age_secs {
                out.push((modified, p));
            }
        }
    }
}

fn collect_shader_cache_files(project_root: &Path, now_secs: u64) -> Vec<PathBuf> {
    let mut game_shaders = Vec::new();
    collect_shader_files_recursive(project_root, 0, 4, 512 * 1024 * 1024, &mut game_shaders);
    game_shaders.sort_by(|a, b| b.0.cmp(&a.0));

    let mut gpu_shaders = Vec::new();
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let base = PathBuf::from(local_app_data);
        for rel in [
            "NVIDIA\\DXCache",
            "NVIDIA\\GLCache",
            "D3DSCache",
            "AMD\\DxCache",
        ] {
            let dir = base.join(rel);
            if dir.exists() {
                collect_recent_gpu_cache_files(
                    &dir,
                    now_secs,
                    7 * 86_400,
                    256 * 1024 * 1024,
                    &mut gpu_shaders,
                );
            }
        }
    }
    gpu_shaders.sort_by(|a, b| b.0.cmp(&a.0));

    let mut result = Vec::with_capacity(game_shaders.len() + gpu_shaders.len());
    result.extend(game_shaders.into_iter().map(|(_, p)| p));
    result.extend(gpu_shaders.into_iter().map(|(_, p)| p));
    result
}

#[cfg(windows)]
fn query_system_cache_bytes() -> u64 {
    #[repr(C)]
    struct PerformanceInformation {
        cb: u32,
        commit_total: usize,
        commit_limit: usize,
        commit_peak: usize,
        physical_total: usize,
        physical_available: usize,
        system_cache: usize,
        kernel_total: usize,
        kernel_paged: usize,
        kernel_nonpaged: usize,
        page_size: usize,
        handle_count: u32,
        process_count: u32,
        thread_count: u32,
    }
    extern "system" {
        fn K32GetPerformanceInfo(p: *mut PerformanceInformation, cb: u32) -> i32;
    }
    let mut pi: PerformanceInformation = unsafe { std::mem::zeroed() };
    pi.cb = std::mem::size_of::<PerformanceInformation>() as u32;
    let ok = unsafe { K32GetPerformanceInfo(&mut pi, pi.cb) };
    if ok != 0 {
        (pi.system_cache as u64).saturating_mul(pi.page_size as u64)
    } else {
        0
    }
}

#[cfg(not(windows))]
fn query_system_cache_bytes() -> u64 {
    0
}

#[tauri::command]
async fn get_live_system_monitor(state: State<'_, AppState>) -> Result<LiveSystemMonitor, String> {
    let monitor = state.monitor_state.clone();
    tokio::task::spawn_blocking(move || {
        let mut guard = monitor
            .lock()
            .map_err(|_| "monitor state lock poisoned".to_string())?;
        guard.sys.refresh_memory_specifics(MemoryRefreshKind::everything());
        guard.sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing().with_disk_usage(),
        );

        let total_ram_bytes = guard.sys.total_memory();
        let available_ram_bytes = guard.sys.available_memory();
        let used_ram_bytes = total_ram_bytes.saturating_sub(available_ram_bytes);
        let standby_cache_bytes = query_system_cache_bytes();

        let mut total_read = 0u64;
        let mut total_write = 0u64;
        for proc in guard.sys.processes().values() {
            let du = proc.disk_usage();
            total_read = total_read.saturating_add(du.total_read_bytes);
            total_write = total_write.saturating_add(du.total_written_bytes);
        }

        let now = Instant::now();
        let (disk_read_bytes_per_sec, disk_write_bytes_per_sec) = match guard.last_sample {
            Some(prev) => {
                let dt = now.duration_since(prev).as_secs_f64().max(0.5);
                let dr = total_read.saturating_sub(guard.last_read_bytes);
                let dw = total_write.saturating_sub(guard.last_write_bytes);
                ((dr as f64 / dt) as u64, (dw as f64 / dt) as u64)
            }
            None => (0, 0),
        };
        guard.last_sample = Some(now);
        guard.last_read_bytes = total_read;
        guard.last_write_bytes = total_write;

        Ok(LiveSystemMonitor {
            total_ram_bytes,
            used_ram_bytes,
            available_ram_bytes,
            standby_cache_bytes,
            disk_read_bytes_per_sec,
            disk_write_bytes_per_sec,
        })
    })
    .await
    .map_err(|e| format!("monitor task failed: {e}"))?
}

#[derive(Debug, Clone, Serialize)]
pub struct ClearStandbyResult {
    pub standby_before_bytes: u64,
    pub standby_after_bytes: u64,
    pub freed_bytes: u64,
}

#[cfg(windows)]
fn purge_standby_list_win() -> Result<(), String> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, HANDLE, LUID};
    use windows::Win32::Security::{
        AdjustTokenPrivileges, LookupPrivilegeValueW, LUID_AND_ATTRIBUTES, SE_PRIVILEGE_ENABLED,
        TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    #[link(name = "ntdll")]
    extern "system" {
        fn NtSetSystemInformation(
            system_information_class: i32,
            system_information: *mut std::ffi::c_void,
            system_information_length: u32,
        ) -> i32;
    }

    const SYSTEM_MEMORY_LIST_INFORMATION: i32 = 80;
    const MEMORY_PURGE_STANDBY_LIST: u32 = 4;
    const STATUS_PRIVILEGE_NOT_HELD: i32 = 0xC000_0061u32 as i32;

    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        )
        .map_err(|e| format!("OpenProcessToken failed: {e}"))?;

        let priv_name: Vec<u16> = "SeProfileSingleProcessPrivilege"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut luid = LUID::default();
        let lookup_res = LookupPrivilegeValueW(None, PCWSTR(priv_name.as_ptr()), &mut luid);
        if let Err(e) = lookup_res {
            let _ = CloseHandle(token);
            return Err(format!("LookupPrivilegeValueW failed: {e}"));
        }

        let tp = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: luid,
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };
        let adj_res = AdjustTokenPrivileges(token, false, Some(&tp), 0, None, None);
        let adj_err = windows::Win32::Foundation::GetLastError();
        let _ = CloseHandle(token);
        if let Err(e) = adj_res {
            return Err(format!("AdjustTokenPrivileges failed: {e}"));
        }
        if adj_err == windows::Win32::Foundation::ERROR_NOT_ALL_ASSIGNED {
            return Err(
                "Administrator privileges required to purge Windows Standby List (run TierBolt as Administrator)."
                    .to_string(),
            );
        }

        let mut command: u32 = MEMORY_PURGE_STANDBY_LIST;
        let status = NtSetSystemInformation(
            SYSTEM_MEMORY_LIST_INFORMATION,
            (&mut command as *mut u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        if status == STATUS_PRIVILEGE_NOT_HELD {
            return Err(
                "Administrator privileges required to purge Windows Standby List (run TierBolt as Administrator)."
                    .to_string(),
            );
        }
        if status != 0 {
            return Err(format!(
                "NtSetSystemInformation(MemoryPurgeStandbyList) failed with NTSTATUS 0x{:08X}",
                status as u32
            ));
        }
    }
    Ok(())
}

#[tauri::command]
async fn clear_standby_ram(state: State<'_, AppState>) -> Result<ClearStandbyResult, String> {
    if state.any_game_running.load(Ordering::Relaxed) {
        return Err(
            "Cannot clear Standby RAM while a game is running. Close the game first to avoid stutter."
                .to_string(),
        );
    }
    tokio::task::spawn_blocking(move || {
        let standby_before_bytes = query_system_cache_bytes();
        #[cfg(windows)]
        {
            purge_standby_list_win()?;
        }
        #[cfg(not(windows))]
        {
            return Err("Clearing Standby RAM is only supported on Windows.".to_string());
        }
        let standby_after_bytes = query_system_cache_bytes();
        let freed_bytes = standby_before_bytes.saturating_sub(standby_after_bytes);
        append_log(
            "INFO",
            &format!(
                "clear_standby_ram: before={} after={} freed={}",
                standby_before_bytes, standby_after_bytes, freed_bytes
            ),
        );
        Ok(ClearStandbyResult {
            standby_before_bytes,
            standby_after_bytes,
            freed_bytes,
        })
    })
    .await
    .map_err(|e| format!("clear_standby_ram task failed: {e}"))?
}

#[tauri::command]
async fn optimize_hdd_drive(drive_letter: String) -> Result<String, String> {
    tokio::task::spawn_blocking(move || {
        let letter = drive_letter
            .trim()
            .chars()
            .next()
            .filter(|c| c.is_ascii_alphabetic())
            .map(|c| c.to_ascii_uppercase())
            .ok_or_else(|| "Invalid drive letter".to_string())?;
        let target = format!("{letter}:");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let output = Command::new("defrag.exe")
                .args([&target, "/O"])
                .creation_flags(0x0800_0000)
                .output()
                .map_err(|e| format!("Failed to run defrag.exe: {e}"))?;
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
                let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
                let detail = if !stderr.is_empty() { stderr } else { stdout };
                return Err(format!(
                    "defrag.exe {target} /O failed (requires Administrator privileges): {detail}"
                ));
            }
            append_log("INFO", &format!("optimize_hdd_drive '{target}' completed"));
            Ok(format!("Optimized drive {target} successfully"))
        }
        #[cfg(not(windows))]
        {
            let _ = target;
            Err("HDD optimization is only supported on Windows".to_string())
        }
    })
    .await
    .map_err(|e| format!("optimize_hdd_drive task failed: {e}"))?
}

#[tauri::command]
async fn prewarm_project_to_ram(
    state: State<'_, AppState>,
    project_root: String,
    config: Option<ScanConfig>,
) -> Result<PrewarmResult, String> {
    let op_guard = ProjectOpGuard::try_acquire(&state.active_project_ops, &project_root, "prewarm")?;
    tokio::task::spawn_blocking(move || {
        let _guard = op_guard;
        let root_path = PathBuf::from(&project_root);
        validate_safe_path(&root_path).map_err(|e| e.to_string())?;
        let cfg = config.unwrap_or_default();

        let sys = System::new_with_specifics(
            RefreshKind::nothing().with_memory(MemoryRefreshKind::everything()),
        );
        let total_ram = sys.total_memory();
        let avail_ram = sys.available_memory();

        // Reserve at least 6 GB or 25% of total RAM for Windows and the game itself.
        let reserve = (6 * 1024 * 1024 * 1024u64).max(total_ram / 4);
        let max_cap = 8 * 1024 * 1024 * 1024u64;
        let budget = avail_ram.saturating_sub(reserve).min(max_cap);
        if budget < 256 * 1024 * 1024 {
            return Err(format!(
                "Available RAM ({:.1} GB) is too low for safe pre-warming (reserving {:.1} GB for Windows/game)",
                avail_ram as f64 / (1024.0 * 1024.0 * 1024.0),
                reserve as f64 / (1024.0 * 1024.0 * 1024.0)
            ));
        }

        let mut assets = scan_directory(&root_path, &cfg).map_err(|e| e.to_string())?;
        let now_secs = now_epoch_secs();
        assets.sort_by_cached_key(|a| std::cmp::Reverse(prewarm_priority_score(a, now_secs)));
        let mut files_warmed = 0usize;
        let mut bytes_warmed = 0u64;
        let mut shader_files_warmed = 0usize;
        let mut shader_bytes_warmed = 0u64;
        let mut skipped_due_to_ram_limit = false;
        let mut buf = vec![0u8; 4 * 1024 * 1024];

        // Phase 1: Warm game-local and recent GPU shader caches (capped at <= 1 GB or 25% of budget).
        let shader_budget = (1024 * 1024 * 1024u64).min(budget / 4);
        let shader_files = collect_shader_cache_files(&root_path, now_secs);
        for shader_path in shader_files {
            if shader_bytes_warmed >= shader_budget || bytes_warmed >= budget {
                break;
            }
            if let Ok(mut f) = open_file_sequential(&shader_path) {
                let mut warmed_this_file = false;
                while shader_bytes_warmed < shader_budget && bytes_warmed < budget {
                    let remaining = (shader_budget - shader_bytes_warmed)
                        .min(budget - bytes_warmed) as usize;
                    let to_read = buf.len().min(remaining);
                    match f.read(&mut buf[..to_read]) {
                        Ok(0) => break,
                        Ok(n) => {
                            let n64 = n as u64;
                            shader_bytes_warmed = shader_bytes_warmed.saturating_add(n64);
                            bytes_warmed = bytes_warmed.saturating_add(n64);
                            warmed_this_file = true;
                        }
                        Err(_) => break,
                    }
                }
                if warmed_this_file {
                    shader_files_warmed += 1;
                    files_warmed += 1;
                }
            }
        }

        // Phase 2: Warm prioritized game assets up to remaining RAM budget.
        for asset in assets {
            if bytes_warmed >= budget {
                skipped_due_to_ram_limit = true;
                break;
            }
            if let Ok(mut f) = open_file_sequential(&asset.path) {
                let mut warmed_this_file = false;
                while bytes_warmed < budget {
                    let remaining = (budget - bytes_warmed) as usize;
                    let to_read = buf.len().min(remaining);
                    match f.read(&mut buf[..to_read]) {
                        Ok(0) => break,
                        Ok(n) => {
                            bytes_warmed = bytes_warmed.saturating_add(n as u64);
                            warmed_this_file = true;
                        }
                        Err(_) => break,
                    }
                }
                if warmed_this_file {
                    files_warmed += 1;
                }
                if bytes_warmed >= budget {
                    skipped_due_to_ram_limit = true;
                }
            }
        }

        append_log(
            "INFO",
            &format!(
                "prewarm_project_to_ram '{}': files={} bytes={} shader_files={} shader_bytes={} avail_ram={} budget={}",
                project_root,
                files_warmed,
                bytes_warmed,
                shader_files_warmed,
                shader_bytes_warmed,
                avail_ram,
                budget
            ),
        );

        Ok(PrewarmResult {
            files_warmed,
            bytes_warmed,
            shader_files_warmed,
            shader_bytes_warmed,
            available_ram_before_bytes: avail_ram,
            ram_budget_bytes: budget,
            skipped_due_to_ram_limit,
        })
    })
    .await
    .map_err(|e| format!("prewarm task failed: {e}"))?
}

fn shallow_dir_size(dir: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in rd.flatten() {
        let p = entry.path();
        if let Ok(meta) = entry.metadata() {
            if meta.is_file() {
                total = total.saturating_add(meta.len());
            } else if meta.is_dir() {
                if let Ok(sub) = std::fs::read_dir(&p) {
                    for s in sub.flatten() {
                        if let Ok(smeta) = s.metadata() {
                            if smeta.is_file() {
                                total = total.saturating_add(smeta.len());
                            }
                        }
                    }
                }
            }
        }
    }
    total
}

#[tauri::command]
async fn get_shader_cache_health() -> Result<Vec<ShaderCacheEntry>, String> {
    tokio::task::spawn_blocking(move || {
        let local_app = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);

        let disks = Disks::new_with_refreshed_list();
        let candidates = [
            ("NVIDIA DXCache", local_app.join("NVIDIA").join("DXCache")),
            ("NVIDIA GLCache", local_app.join("NVIDIA").join("GLCache")),
            ("AMD DxCache", local_app.join("AMD").join("DxCache")),
            ("DirectX Shader Cache", local_app.join("D3DSCache")),
        ];

        let entries = candidates
            .into_iter()
            .map(|(name, path)| {
                let exists = path.is_dir();
                let size_bytes = if exists { shallow_dir_size(&path) } else { 0 };
                let path_str = path.to_string_lossy().to_string();
                let drive_letter = path_str.chars().take(2).collect::<String>().to_uppercase();
                let on_ssd = disks
                    .list()
                    .iter()
                    .find(|d| {
                        d.mount_point()
                            .to_string_lossy()
                            .to_uppercase()
                            .starts_with(&drive_letter)
                    })
                    .map(|d| matches!(d.kind(), DiskKind::SSD))
                    .unwrap_or(true);
                ShaderCacheEntry {
                    name: name.to_string(),
                    path: path_str,
                    exists,
                    size_bytes,
                    drive_letter,
                    on_ssd,
                }
            })
            .collect();
        Ok(entries)
    })
    .await
    .map_err(|e| format!("shader cache health task failed: {e}"))?
}

#[tauri::command]
fn open_log_folder() -> Result<String, String> {
    let path = log_file_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let _ = Command::new("explorer.exe")
                .arg(dir)
                .creation_flags(0x0800_0000)
                .spawn();
        }
    }
    Ok(path.to_string_lossy().to_string())
}

#[tauri::command]
async fn validate_cache_integrity() -> Result<CacheValidationReport, String> {
    tokio::task::spawn_blocking(move || {
        let journal = JournalDb::open(&journal_path()).map_err(|e| e.to_string())?;
        let report = journal
            .validate_active_entries()
            .map_err(|e| e.to_string())?;
        append_log(
            "INFO",
            &format!(
                "validate_cache_integrity: checked={} healthy={} patched={} broken={} cleaned_bytes={}",
                report.checked_count,
                report.healthy_count,
                report.patched_count,
                report.broken_count,
                report.cleaned_bytes
            ),
        );
        Ok(report)
    })
    .await
    .map_err(|e| format!("validate_cache_integrity task failed: {e}"))?
}

#[tauri::command]
fn sync_watcher_state(
    state: State<'_, AppState>,
    projects: Vec<WatcherProjectInfo>,
    ignored_roots: Option<Vec<String>>,
    auto_watcher_enabled: Option<bool>,
    auto_boost_on_exit: bool,
    ssd_cache_dir: String,
    ssd_quota_bytes: u64,
    lru_cooldown_hours: u64,
) -> Result<(), String> {
    let cache_path = PathBuf::from(&ssd_cache_dir);
    validate_safe_path(&cache_path).map_err(|e| e.to_string())?;
    let pinned_roots: Vec<PathBuf> = projects
        .iter()
        .filter(|p| p.pinned)
        .map(|p| PathBuf::from(&p.root_path))
        .collect();
    let mut cfg = state
        .watcher_config
        .lock()
        .map_err(|_| "watcher config lock poisoned".to_string())?;
    cfg.projects = projects;
    cfg.ignored_roots = ignored_roots.unwrap_or_default();
    cfg.auto_watcher_enabled = auto_watcher_enabled.unwrap_or(true);
    cfg.auto_boost_on_exit = auto_boost_on_exit;
    cfg.ssd_cache_dir = cache_path.clone();
    cfg.ssd_quota_bytes = ssd_quota_bytes;
    cfg.lru_cooldown_hours = lru_cooldown_hours;
    drop(cfg);

    let cooldown_secs = lru_cooldown_hours.saturating_mul(3600);
    std::thread::spawn(move || {
        let _ = send_ipc_request(&IpcRequest::UpdateConfig {
            ssd_cache_dir: cache_path,
            ssd_quota_bytes,
            cooldown_secs,
            pinned_roots,
        });
    });
    Ok(())
}

fn roots_overlap(a: &str, b: &str) -> bool {
    let al = a.trim_end_matches(['\\', '/']).to_ascii_lowercase();
    let bl = b.trim_end_matches(['\\', '/']).to_ascii_lowercase();
    if al.is_empty() || bl.is_empty() {
        return false;
    }
    al == bl || al.starts_with(&format!("{bl}\\")) || bl.starts_with(&format!("{al}\\"))
}

fn is_launcher_or_helper_exe(exe_path: &Path) -> bool {
    let fname = exe_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    for kw in [
        "launcher",
        "updater",
        "patcher",
        "bootstrapper",
        "crashreport",
        "anticheat",
        "easyanticheat",
        "battleye",
        "webview",
        "redist",
        "setup",
        "unins",
        "installer",
        "zfgamebrowser",
        "crashhandler",
        "crashpad",
        "qtwebengine",
        "cefview",
        "platformprocess",
    ] {
        if fname.contains(kw) {
            return true;
        }
    }
    false
}

fn detect_game_root_from_exe(exe_path: &Path, ssd_cache_dir: &Path) -> Option<(String, PathBuf)> {
    let exe_str = exe_path.to_string_lossy();
    let exe_lower = exe_str.to_ascii_lowercase();

    // Skip processes running from the SSD cache drive or Windows/system/temp folders
    let ssd_prefix = ssd_cache_dir
        .to_string_lossy()
        .chars()
        .take(2)
        .collect::<String>()
        .to_ascii_lowercase();
    if (!ssd_prefix.is_empty() && exe_lower.starts_with(&ssd_prefix))
        || exe_lower.contains("\\windows\\")
        || exe_lower.contains("\\system32\\")
        || exe_lower.contains("\\appdata\\")
        || exe_lower.contains("\\temp\\")
    {
        return None;
    }

    // 1. Known launcher directory layouts (Steam, Epic, GOG, Xbox)
    for marker in [
        "\\steamapps\\common\\",
        "\\epic games\\",
        "\\gog games\\",
        "\\xboxgames\\",
    ] {
        if let Some(pos) = exe_lower.find(marker) {
            let after = &exe_str[pos + marker.len()..];
            if let Some(game_folder) = after.split(['\\', '/']).next() {
                if !game_folder.is_empty() {
                    let root = format!("{}{}", &exe_str[..pos + marker.len()], game_folder);
                    return Some((game_folder.to_string(), PathBuf::from(root)));
                }
            }
        }
    }

    // 2. Standalone games (e.g. Wuthering Waves / PlayStone / HoYoPlay / custom HDD folders)
    let skip_dirs = [
        "binaries",
        "win64",
        "win32",
        "engine",
        "client",
        "x64",
        "x86",
        "shipping",
        "bin",
    ];
    let generic_containers = [
        "games",
        "program files",
        "program files (x86)",
        "playstone",
        "hoyoplay",
        "riot games",
    ];

    let mut cur = exe_path.parent()?;
    for _ in 0..5 {
        let name = cur.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let name_lower = name.to_ascii_lowercase();
        if name.is_empty() || cur.parent().is_none() || generic_containers.contains(&name_lower.as_str()) {
            break;
        }
        if !skip_dirs.contains(&name_lower.as_str()) {
            let has_ue_paks = cur.join("Content").join("Paks").is_dir()
                || cur.join("Client").join("Content").join("Paks").is_dir();
            let has_unity_data = std::fs::read_dir(cur)
                .ok()
                .map(|rd| {
                    rd.flatten()
                        .any(|e| e.file_name().to_string_lossy().ends_with("_Data"))
                })
                .unwrap_or(false);
            if has_ue_paks || has_unity_data {
                return Some((name.to_string(), cur.to_path_buf()));
            }
            if let Ok(assets) = scan_directory(cur, &ScanConfig::default()) {
                if !assets.is_empty() {
                    return Some((name.to_string(), cur.to_path_buf()));
                }
            }
        }
        cur = match cur.parent() {
            Some(p) => p,
            None => break,
        };
    }

    None
}

fn spawn_in_app_watcher(
    app: tauri::AppHandle,
    watcher_config: Arc<Mutex<SharedWatcherConfig>>,
    active_project_ops: Arc<Mutex<HashSet<String>>>,
    cancel_project_ops: Arc<Mutex<HashSet<String>>>,
    any_game_running: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {
        append_log("INFO", "In-app process watcher started (3s poll)");
        let mut sys = System::new();
        let mut active_projects: HashSet<String> = HashSet::new();
        let mut pending_auto_boost: HashMap<String, WatcherProjectInfo> = HashMap::new();
        let mut checked_non_game_exes: HashSet<String> = HashSet::new();
        let mut last_touch_at: HashMap<String, u64> = HashMap::new();

        loop {
            let poll_secs = if any_game_running.load(Ordering::Relaxed) {
                7
            } else {
                3
            };
            std::thread::sleep(Duration::from_secs(poll_secs));

            let mut cfg_snapshot = match watcher_config.lock() {
                Ok(guard) => guard.clone(),
                Err(_) => continue,
            };

            if !cfg_snapshot.auto_watcher_enabled {
                any_game_running.store(false, Ordering::Relaxed);
                continue;
            }

            sys.refresh_processes(ProcessesToUpdate::All, true);

            let mut running_now: HashSet<String> = HashSet::new();
            let mut newly_detected: Vec<(WatcherProjectInfo, usize)> = Vec::new();
            let mut newly_detected_roots: HashSet<String> = HashSet::new();

            for process in sys.processes().values() {
                if let Some(exe_path) = process.exe() {
                    if is_launcher_or_helper_exe(exe_path) {
                        continue;
                    }
                    let exe_lower = exe_path.to_string_lossy().to_ascii_lowercase();
                    let mut matched_existing = false;
                    for proj in &cfg_snapshot.projects {
                        let root_lower = proj.root_path.to_ascii_lowercase();
                        if !root_lower.is_empty() && exe_lower.starts_with(&root_lower) {
                            running_now.insert(proj.id.clone());
                            matched_existing = true;
                        }
                    }

                    if !matched_existing && !checked_non_game_exes.contains(&exe_lower) {
                        if checked_non_game_exes.len() > 2000 {
                            checked_non_game_exes.clear();
                        }
                        checked_non_game_exes.insert(exe_lower.clone());
                        if let Some((game_name, root_dir)) =
                            detect_game_root_from_exe(exe_path, &cfg_snapshot.ssd_cache_dir)
                        {
                            let root_str = root_dir.to_string_lossy().to_string();
                            let root_lower = root_str.to_ascii_lowercase();
                            let is_ignored = cfg_snapshot
                                .ignored_roots
                                .iter()
                                .any(|ig| ig.to_ascii_lowercase() == root_lower);
                            let already_known = cfg_snapshot
                                .projects
                                .iter()
                                .any(|p| roots_overlap(&p.root_path, &root_str))
                                || newly_detected_roots
                                    .iter()
                                    .any(|r| roots_overlap(r, &root_str));

                            if !is_ignored && !already_known {
                                if let Ok(assets) = scan_directory(&root_dir, &ScanConfig::default()) {
                                    if !assets.is_empty() {
                                        let total_bytes: u64 =
                                            assets.iter().map(|a| a.size_bytes).sum();
                                        let asset_count = assets.len();
                                        static AUTO_ID_SEQ: std::sync::atomic::AtomicU64 =
                                            std::sync::atomic::AtomicU64::new(1);
                                        let seq = AUTO_ID_SEQ.fetch_add(1, Ordering::Relaxed);
                                        let new_id = format!("auto-{}-{}", now_epoch_secs(), seq);
                                        let info = WatcherProjectInfo {
                                            id: new_id,
                                            name: game_name,
                                            root_path: root_str,
                                            pinned: false,
                                            auto_boost_on_exit: false,
                                            on_hdd: true,
                                            boosted_bytes: 0,
                                            total_size_bytes: total_bytes,
                                        };
                                        newly_detected_roots.insert(root_lower);
                                        newly_detected.push((info, asset_count));
                                    } else {
                                        append_log(
                                            "INFO",
                                            &format!(
                                                "Skipped HDD exe {} (no >100MB whitelisted assets in {})",
                                                exe_path.display(),
                                                root_dir.display()
                                            ),
                                        );
                                    }
                                }
                            }
                        } else if !exe_lower.is_empty() && !exe_lower.starts_with("c:") {
                            append_log(
                                "INFO",
                                &format!(
                                    "Unmatched non-C: process: {}",
                                    exe_path.display()
                                ),
                            );
                        }
                    }
                }
            }

            let now = now_epoch_secs();

            for (info, asset_count) in newly_detected {
                append_log(
                    "INFO",
                    &format!(
                        "Auto-detected running HDD game: {} at {} ({} assets, {} bytes)",
                        info.name, info.root_path, asset_count, info.total_size_bytes
                    ),
                );
                let _ = app.emit(
                    "game-auto-added",
                    GameAutoAddedEvent {
                        id: info.id.clone(),
                        name: info.name.clone(),
                        root_path: info.root_path.clone(),
                        total_size_bytes: info.total_size_bytes,
                        asset_count,
                        last_played_at: now,
                    },
                );
                running_now.insert(info.id.clone());
                pending_auto_boost.insert(info.id.clone(), info.clone());
                if let Ok(mut guard) = watcher_config.lock() {
                    if !guard
                        .projects
                        .iter()
                        .any(|p| p.root_path.eq_ignore_ascii_case(&info.root_path))
                    {
                        guard.projects.push(info.clone());
                    }
                }
                cfg_snapshot.projects.push(info);
            }

            // Newly started or active games
            any_game_running.store(!running_now.is_empty(), Ordering::Relaxed);
            for proj in &cfg_snapshot.projects {
                if running_now.contains(&proj.id) {
                    if !active_projects.contains(&proj.id) {
                        append_log(
                            "INFO",
                            &format!("Game started: {} ({})", proj.name, proj.root_path),
                        );
                        let _ = app.emit(
                            "game-activity",
                            GameActivityEvent {
                                project_id: proj.id.clone(),
                                status: "playing".to_string(),
                                last_played_at: now,
                            },
                        );
                        if proj.on_hdd && proj.boosted_bytes < proj.total_size_bytes {
                            pending_auto_boost.insert(proj.id.clone(), proj.clone());
                        }
                    }
                    let should_touch = last_touch_at
                        .get(&proj.id)
                        .map(|prev| now.saturating_sub(*prev) >= 60)
                        .unwrap_or(true);
                    if should_touch {
                        if let Ok(db) = JournalDb::open(&journal_path()) {
                            let _ = db.touch_last_accessed(Path::new(&proj.root_path), now);
                            last_touch_at.insert(proj.id.clone(), now);
                        }
                    }
                }
            }

            // Exited games -> wait for file locks to clear, validate integrity, then auto-boost if queued
            let exited: Vec<String> = active_projects
                .difference(&running_now)
                .cloned()
                .collect();

            for proj_id in exited {
                if let Some(proj) = pending_auto_boost.remove(&proj_id) {
                    if cfg_snapshot.auto_boost_on_exit && proj.auto_boost_on_exit {
                        let app_clone = app.clone();
                        let active_ops_clone = Arc::clone(&active_project_ops);
                        let cancel_ops_clone = Arc::clone(&cancel_project_ops);
                        let ssd_cache_dir_str =
                            cfg_snapshot.ssd_cache_dir.to_string_lossy().to_string();
                        let ssd_quota_bytes = cfg_snapshot.ssd_quota_bytes;
                        let proj_id_clone = proj_id.clone();
                        let any_game_running_clone = Arc::clone(&any_game_running);

                        std::thread::spawn(move || {
                            std::thread::sleep(Duration::from_secs(10));
                            // Game Mode Auto-Pause: defer heavy SSD copy while another game is actively playing
                            let mut paused_logged = false;
                            while any_game_running_clone.load(Ordering::Relaxed) {
                                if !paused_logged {
                                    append_log(
                                        "INFO",
                                        &format!(
                                            "Game Mode Auto-Pause: deferring auto-copy for {} while another game is running",
                                            proj.name
                                        ),
                                    );
                                    paused_logged = true;
                                }
                                std::thread::sleep(Duration::from_secs(5));
                            }
                            // Re-check after 10s in case a launcher restarted into the main game exe
                            let mut check_sys = System::new();
                            check_sys.refresh_processes(ProcessesToUpdate::All, true);
                            let root_lower = proj.root_path.to_ascii_lowercase();
                            let still_running = check_sys.processes().values().any(|p| {
                                p.exe()
                                    .map(|ep| {
                                        !is_launcher_or_helper_exe(ep)
                                            && ep
                                                .to_string_lossy()
                                                .to_ascii_lowercase()
                                                .starts_with(&root_lower)
                                    })
                                    .unwrap_or(false)
                            });
                            if still_running {
                                append_log(
                                    "INFO",
                                    &format!(
                                        "Skipping auto-copy for {}: game process is still running after 10s",
                                        proj.name
                                    ),
                                );
                                return;
                            }

                            append_log("INFO", &format!("Game exited: {proj_id_clone}"));
                            let _ = app_clone.emit(
                                "game-activity",
                                GameActivityEvent {
                                    project_id: proj_id_clone,
                                    status: "exited".to_string(),
                                    last_played_at: now,
                                },
                            );

                            let _op_guard = match ProjectOpGuard::try_acquire(
                                &active_ops_clone,
                                &proj.root_path,
                                "auto-boost",
                            ) {
                                Ok(guard) => guard,
                                Err(err) => {
                                    append_log(
                                        "INFO",
                                        &format!(
                                            "Skipping auto-copy for {}: {err}",
                                            proj.name
                                        ),
                                    );
                                    return;
                                }
                            };

                            if let Ok(db) = JournalDb::open(&journal_path()) {
                                let _ = db.validate_active_entries();
                            }
                            let _ = app_clone.emit(
                                "auto-boost-started",
                                AutoBoostStartedEvent {
                                    project_id: proj.id.clone(),
                                    project_name: proj.name.clone(),
                                    root_path: proj.root_path.clone(),
                                },
                            );
                            match execute_boost_project(
                                &app_clone,
                                proj.root_path.clone(),
                                ssd_cache_dir_str,
                                None,
                                Some(ssd_quota_bytes),
                                Some(&cancel_ops_clone),
                            ) {
                                Ok(res) => {
                                    append_log(
                                        "INFO",
                                        &format!(
                                            "Auto-copy on exit finished for {}: {}/{} bytes ({:.1}%)",
                                            proj.name,
                                            res.copied_bytes,
                                            res.total_candidate_bytes,
                                            res.coverage_pct
                                        ),
                                    );
                                    let _ = app_clone.emit(
                                        "post-game-notification",
                                        PostGameNotificationEvent {
                                            project_id: proj.id,
                                            project_name: proj.name,
                                            copied_bytes: res.copied_bytes,
                                            total_candidate_bytes: res.total_candidate_bytes,
                                            coverage_pct: res.coverage_pct,
                                            needs_more_quota: res.needs_more_quota,
                                            recommended_quota_gb: res.recommended_quota_gb,
                                            stopped_by_free_space: res.stopped_by_free_space_guardrail,
                                        },
                                    );
                                }
                                Err(err) => {
                                    append_log(
                                        "ERROR",
                                        &format!("Auto-copy on exit failed for {}: {err}", proj.name),
                                    );
                                    let _ = app_clone.emit(
                                        "auto-boost-failed",
                                        AutoBoostFailedEvent {
                                            project_id: proj.id,
                                            project_name: proj.name,
                                            error: err,
                                        },
                                    );
                                }
                            }
                        });
                    } else {
                        append_log("INFO", &format!("Game exited: {proj_id}"));
                        let _ = app.emit(
                            "game-activity",
                            GameActivityEvent {
                                project_id: proj_id.clone(),
                                status: "exited".to_string(),
                                last_played_at: now,
                            },
                        );
                    }
                } else {
                    append_log("INFO", &format!("Game exited: {proj_id}"));
                    let _ = app.emit(
                        "game-activity",
                        GameActivityEvent {
                            project_id: proj_id.clone(),
                            status: "exited".to_string(),
                            last_played_at: now,
                        },
                    );
                }
            }

            active_projects = running_now;
        }
    });
}

#[cfg(windows)]
fn trim_process_working_set() {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        GetCurrentProcess, OpenProcess, SetProcessWorkingSetSize, PROCESS_QUERY_INFORMATION,
        PROCESS_SET_QUOTA,
    };

    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }

    // Best-effort trim of child WebView2 processes to release memory while minimized to tray.
    let self_pid = sysinfo::Pid::from_u32(std::process::id());
    let mut sys = System::new();
    sys.refresh_processes(ProcessesToUpdate::All, true);
    for (pid, proc_info) in sys.processes() {
        if proc_info.parent() == Some(self_pid) {
            unsafe {
                if let Ok(handle) = OpenProcess(
                    PROCESS_SET_QUOTA | PROCESS_QUERY_INFORMATION,
                    false,
                    pid.as_u32(),
                ) {
                    let _ = SetProcessWorkingSetSize(handle, usize::MAX, usize::MAX);
                    let _ = CloseHandle(handle);
                }
            }
        }
    }
}

#[cfg(not(windows))]
fn trim_process_working_set() {}

#[tauri::command]
fn minimize_to_tray(window: tauri::Window) {
    let _ = window.hide();
    trim_process_working_set();
    append_log("INFO", "Minimized to tray and trimmed working set RAM (self + WebView2)");
}

fn sync_and_unmount_ramdisk_before_quit(app: &tauri::AppHandle) {
    if let Ok(IpcResponse::RamDiskStatus(status)) =
        send_ipc_request(&IpcRequest::GetRamDiskStatus)
    {
        if status.mounted {
            if let Some(mp) = status.mount_point {
                let backup_dir = app
                    .try_state::<AppState>()
                    .and_then(|s| s.active_ramdisk_backup.lock().ok().and_then(|g| g.clone()))
                    .map(|(_, bd)| bd);
                let _ = send_ipc_request(&IpcRequest::UnmountRamDisk {
                    mount_point: mp,
                    backup_dir,
                });
            }
        }
    }
}

#[tauri::command]
fn quit_app(app: tauri::AppHandle) {
    sync_and_unmount_ramdisk_before_quit(&app);
    app.exit(0);
}

#[tauri::command]
fn get_auto_start() -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let out = Command::new("reg.exe")
            .args([
                "query",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "TierBolt",
            ])
            .creation_flags(0x0800_0000)
            .output();
        return out.map(|o| o.status.success()).unwrap_or(false);
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[tauri::command]
fn set_auto_start(enabled: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let run_key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
        if enabled {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let val = format!("\"{}\" --minimized", exe.display());
            let status = Command::new("reg.exe")
                .args(["add", run_key, "/v", "TierBolt", "/t", "REG_SZ", "/d", &val, "/f"])
                .creation_flags(0x0800_0000)
                .status()
                .map_err(|e| format!("failed to update startup registry: {e}"))?;
            if !status.success() {
                return Err(format!("reg.exe add failed with status {status}"));
            }
        } else {
            let _ = Command::new("reg.exe")
                .args(["delete", run_key, "/v", "TierBolt", "/f"])
                .creation_flags(0x0800_0000)
                .status();
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = enabled;
        Err("Auto-start is only supported on Windows".to_string())
    }
}

fn dpapi_key_path() -> PathBuf {
    journal_path()
        .parent()
        .map(|p| p.join("gemini_key.dpapi"))
        .unwrap_or_else(|| PathBuf::from("gemini_key.dpapi"))
}

#[cfg(windows)]
fn dpapi_protect(plaintext: &[u8]) -> Result<Vec<u8>, String> {
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{
        CryptProtectData, CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN,
    };

    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: plaintext.len() as u32,
        pbData: plaintext.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();
    // SAFETY: `in_blob` points to `plaintext` for the duration of the call; `out_blob.pbData` is freed via `LocalFree`.
    unsafe {
        CryptProtectData(
            &in_blob,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
        .map_err(|e| format!("DPAPI CryptProtectData failed: {e}"))?;
        let slice = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize);
        let result = slice.to_vec();
        let _ = LocalFree(HLOCAL(out_blob.pbData as *mut _));
        Ok(result)
    }
}

#[cfg(windows)]
fn dpapi_unprotect(ciphertext: &[u8]) -> Result<Vec<u8>, String> {
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{
        CryptUnprotectData, CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN,
    };

    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: ciphertext.len() as u32,
        pbData: ciphertext.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();
    // SAFETY: `in_blob` points to `ciphertext` for the duration of the call; `out_blob.pbData` is freed via `LocalFree`.
    unsafe {
        CryptUnprotectData(
            &in_blob,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
        .map_err(|e| format!("DPAPI CryptUnprotectData failed: {e}"))?;
        let slice = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize);
        let result = slice.to_vec();
        let _ = LocalFree(HLOCAL(out_blob.pbData as *mut _));
        Ok(result)
    }
}

#[tauri::command]
fn save_secure_api_key(key: String) -> Result<(), String> {
    let path = dpapi_key_path();
    let trimmed = key.trim();
    if trimmed.is_empty() {
        if path.exists() {
            let _ = std::fs::remove_file(&path);
        }
        return Ok(());
    }
    #[cfg(windows)]
    {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let encrypted = dpapi_protect(trimmed.as_bytes())?;
        std::fs::write(&path, encrypted).map_err(|e| format!("failed to write DPAPI key: {e}"))
    }
    #[cfg(not(windows))]
    {
        Err("DPAPI secure key storage is only supported on Windows".to_string())
    }
}

#[tauri::command]
fn load_secure_api_key() -> Result<String, String> {
    let path = dpapi_key_path();
    if !path.exists() {
        return Ok(String::new());
    }
    #[cfg(windows)]
    {
        let encrypted =
            std::fs::read(&path).map_err(|e| format!("failed to read DPAPI key: {e}"))?;
        let decrypted = dpapi_unprotect(&encrypted)?;
        String::from_utf8(decrypted).map_err(|e| format!("invalid UTF-8 in DPAPI key: {e}"))
    }
    #[cfg(not(windows))]
    {
        Ok(String::new())
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.show();
                let _ = win.unminimize();
                let _ = win.set_focus();
            }
        }))
        .manage(AppState::default())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let open_item =
                tauri::menu::MenuItem::with_id(app, "open", "Open TierBolt", true, None::<&str>)?;
            let quit_item =
                tauri::menu::MenuItem::with_id(app, "quit", "Quit TierBolt", true, None::<&str>)?;
            let tray_menu = tauri::menu::Menu::with_items(app, &[&open_item, &quit_item])?;

            let mut tray_builder = tauri::tray::TrayIconBuilder::new()
                .menu(&tray_menu)
                .tooltip("TierBolt — Smart Storage Tiering")
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "open" => {
                        if let Some(win) = app.get_webview_window("main") {
                            let _ = win.show();
                            let _ = win.unminimize();
                            let _ = win.set_focus();
                        }
                    }
                    "quit" => {
                        sync_and_unmount_ramdisk_before_quit(app);
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let tauri::tray::TrayIconEvent::Click {
                        button: tauri::tray::MouseButton::Left,
                        button_state: tauri::tray::MouseButtonState::Up,
                        ..
                    } = event
                    {
                        if let Some(win) = tray.app_handle().get_webview_window("main") {
                            let _ = win.show();
                            let _ = win.unminimize();
                            let _ = win.set_focus();
                        }
                    }
                });

            if let Some(icon) = app.default_window_icon() {
                tray_builder = tray_builder.icon(icon.clone());
            }
            tray_builder.build(app)?;

            if std::env::args().any(|a| a == "--minimized") {
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.hide();
                }
            }

            let state = app.state::<AppState>();
            spawn_in_app_watcher(
                app.handle().clone(),
                state.watcher_config.clone(),
                state.active_project_ops.clone(),
                state.cancel_project_ops.clone(),
                state.any_game_running.clone(),
            );
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    api.prevent_close();
                    let _ = window.emit("close-requested", ());
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_runtime_info,
            get_dashboard_stats,
            get_storage_drives,
            benchmark_drive,
            check_symlink_privilege,
            open_developer_settings,
            discover_installed_games,
            scan_folder,
            list_asset_folders,
            boost_folder_junction,
            restore_folder_junction,
            boost_single_file,
            restore_single_file,
            open_folder,
            cancel_project_operation,
            boost_project,
            restore_project,
            cleanup_uninstalled_project_cache,
            compress_project,
            optimize_hdd_drive,
            prewarm_project_to_ram,
            get_live_system_monitor,
            clear_standby_ram,
            get_shader_cache_health,
            validate_cache_integrity,
            sync_watcher_state,
            open_log_folder,
            load_ui_state,
            save_ui_state,
            get_recovery_status,
            get_ramdisk_status,
            mount_ramdisk,
            unmount_ramdisk,
            sync_ramdisk,
            minimize_to_tray,
            quit_app,
            get_auto_start,
            set_auto_start,
            save_secure_api_key,
            load_secure_api_key,
        ])
        .run(tauri::generate_context!())
        .expect("error while running TierBolt Tauri application");
}
