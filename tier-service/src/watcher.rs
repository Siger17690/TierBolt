use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sysinfo::{ProcessesToUpdate, System};
use tier_core::journal::JournalDb;
use tier_core::models::{JournalOperation, JournalState, RamDiskConfig};
use tier_core::mover::restore_file;
use tokio::sync::{watch, Mutex};
use tracing::{debug, info, warn};

use crate::ramdisk;

/// Default 72-hour (3-day) cooldown in seconds before idle SSD assets become eligible for eviction.
pub const DEFAULT_COOLDOWN_SECS: u64 = 72 * 3600;
/// Default process polling interval (3 seconds per SPEC.md).
pub const DEFAULT_POLL_INTERVAL: Duration = Duration::from_secs(3);

#[derive(Debug, Clone)]
pub struct WatcherConfig {
    pub poll_interval: Duration,
    pub cooldown_secs: u64,
    pub ssd_quota_bytes: u64,
    #[allow(dead_code)]
    pub ssd_cache_dir: PathBuf,
    /// Optional list of watched game executable names (lowercased, e.g. `"cyberpunk2077.exe"`).
    pub watched_exes: Vec<String>,
    /// Root folders of pinned games that must never be evicted by LRU.
    pub pinned_roots: Vec<PathBuf>,
}

impl Default for WatcherConfig {
    fn default() -> Self {
        Self {
            poll_interval: DEFAULT_POLL_INTERVAL,
            cooldown_secs: DEFAULT_COOLDOWN_SECS,
            ssd_quota_bytes: 50 * 1024 * 1024 * 1024, // 50 GB default
            ssd_cache_dir: PathBuf::from(r"C:\SmartTierCache"),
            watched_exes: Vec::new(),
            pinned_roots: Vec::new(),
        }
    }
}

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Runs the background process watcher & Smart LRU eviction loop.
///
/// - Polls running processes every 3 seconds via `sysinfo`.
/// - Updates `last_accessed` timestamps when a watched game/app is active.
/// - Syncs RAMDisk to persistent backup when a watched game exits.
/// - Enforces 48h cooldown + Smart LRU eviction when SSD quota is exceeded.
pub async fn run_watcher(
    journal: Arc<Mutex<JournalDb>>,
    journal_path: PathBuf,
    config: Arc<Mutex<WatcherConfig>>,
    active_ramdisk: Arc<Mutex<Option<RamDiskConfig>>>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let mut sys = System::new();
    let mut previously_running: HashSet<String> = HashSet::new();
    let mut last_eviction_check = 0u64;

    info!("Background process watcher started (3s poll)");

    loop {
        let poll_interval = {
            let cfg = config.lock().await;
            cfg.poll_interval
        };

        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    info!("Process watcher received shutdown signal");
                    break;
                }
            }
            _ = tokio::time::sleep(poll_interval) => {}
        }

        sys.refresh_processes(ProcessesToUpdate::All, true);

        let cfg_snapshot = config.lock().await.clone();
        let watched_set: HashSet<String> = cfg_snapshot
            .watched_exes
            .iter()
            .map(|s| s.to_ascii_lowercase())
            .collect();

        let mut currently_running: HashSet<String> = HashSet::new();
        for process in sys.processes().values() {
            let proc_name = process.name().to_string_lossy().to_ascii_lowercase();
            if watched_set.contains(&proc_name) {
                currently_running.insert(proc_name);
            }
        }

        let now = now_epoch_secs();

        // Update `last_accessed` for active boosted entries if any watched process is running
        if !currently_running.is_empty() {
            let db = journal.lock().await;
            if let Ok(entries) = db.list_active_boosted() {
                for entry in entries {
                    let src_lower = entry.source_path.to_string_lossy().to_ascii_lowercase();
                    let matches_running = currently_running.iter().any(|exe| {
                        let stem = exe.trim_end_matches(".exe");
                        src_lower.contains(stem)
                    });
                    if matches_running || watched_set.is_empty() {
                        if let Err(err) = db.touch_last_accessed(&entry.source_path, now) {
                            debug!(tx_id = %entry.tx_id, %err, "Failed to update last_accessed");
                        }
                    }
                }
            }
        }

        // Detect game exit -> sync RAMDisk shader cache to persistent storage
        let exited_games: Vec<String> = previously_running
            .difference(&currently_running)
            .cloned()
            .collect();
        if !exited_games.is_empty() {
            info!(?exited_games, "Detected watched game exit; syncing RAMDisk if mounted");
            let rd_cfg = active_ramdisk.lock().await.clone();
            if let Some(rd_cfg) = rd_cfg {
                let sync_res = tokio::task::spawn_blocking(move || {
                    ramdisk::sync_ramdisk(&rd_cfg.mount_point, &rd_cfg.backup_dir)
                })
                .await;
                match sync_res {
                    Ok(Ok(_)) => {}
                    Ok(Err(err)) => {
                        warn!(%err, "Failed to sync RAMDisk on game exit");
                    }
                    Err(err) => {
                        warn!(%err, "RAMDisk sync task failed on game exit");
                    }
                }
            }
        }
        previously_running = currently_running;

        // Run cache integrity check + cooldown + Smart LRU eviction check every 60 seconds
        if now.saturating_sub(last_eviction_check) >= 60 {
            last_eviction_check = now;
            let jpath = journal_path.clone();
            if let Ok(Ok(report)) = tokio::task::spawn_blocking(move || {
                let db = JournalDb::open(&jpath)?;
                db.validate_active_entries()
            })
            .await
            {
                if report.patched_count > 0 || report.broken_count > 0 {
                    info!(
                        patched = report.patched_count,
                        broken = report.broken_count,
                        cleaned_bytes = report.cleaned_bytes,
                        "Periodic cache integrity check completed"
                    );
                }
            }
            if let Err(err) =
                enforce_lru_and_cooldown(&journal, &journal_path, &cfg_snapshot, now).await
            {
                warn!(%err, "Smart LRU eviction pass failed");
            }
        }
    }
}

/// Evicts Least Recently Used boosted files when:
/// 1. `now - last_accessed >= cooldown_secs` (default 48 hours), OR
/// 2. Total SSD cache usage exceeds `ssd_quota_bytes`.
async fn enforce_lru_and_cooldown(
    journal: &Arc<Mutex<JournalDb>>,
    journal_path: &Path,
    cfg: &WatcherConfig,
    now: u64,
) -> Result<(), String> {
    let mut candidates = {
        let db = journal.lock().await;
        db.list_active_boosted().map_err(|e| e.to_string())?
    };

    // Only consider completed BOOST transactions
    candidates.retain(|e| {
        e.operation == JournalOperation::Boost && e.state == JournalState::Completed
    });

    if candidates.is_empty() {
        return Ok(());
    }

    // Sort Least Recently Used first (smallest `last_accessed` first)
    candidates.sort_by_key(|e| e.last_accessed);

    let mut total_ssd_used: u64 = candidates.iter().map(|e| e.file_size).sum();

    for entry in candidates {
        let is_pinned = cfg
            .pinned_roots
            .iter()
            .any(|root| entry.source_path.starts_with(root));
        if is_pinned {
            continue;
        }

        let age_secs = now.saturating_sub(entry.last_accessed);
        let expired = age_secs >= cfg.cooldown_secs;
        let over_quota = total_ssd_used > cfg.ssd_quota_bytes;

        if !expired && !over_quota {
            break;
        }

        info!(
            tx_id = %entry.tx_id,
            source = %entry.source_path.display(),
            target = %entry.target_path.display(),
            expired,
            over_quota,
            "Evicting LRU asset from SSD back to HDD"
        );

        let jpath = journal_path.to_path_buf();
        let src = entry.source_path.clone();
        let dst = entry.target_path.clone();
        let restore_res = tokio::task::spawn_blocking(move || {
            let db = JournalDb::open(&jpath)?;
            restore_file(&db, &src, &dst)
        })
        .await;

        match restore_res {
            Ok(Ok(_)) => {
                total_ssd_used = total_ssd_used.saturating_sub(entry.file_size);
            }
            Ok(Err(err)) => {
                warn!(
                    source = %entry.source_path.display(),
                    %err,
                    "Failed to evict asset; will retry on next pass"
                );
            }
            Err(err) => {
                warn!(
                    source = %entry.source_path.display(),
                    %err,
                    "Eviction task failed to join; will retry on next pass"
                );
            }
        }
    }

    Ok(())
}
