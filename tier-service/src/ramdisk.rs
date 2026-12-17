use std::path::{Component, Path, PathBuf, Prefix};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sysinfo::System;
use thiserror::Error;
use tier_core::models::{RamDiskConfig, RamDiskStatus};
use tracing::{info, warn};

const MIN_SYSTEM_RAM_BYTES: u64 = 16 * 1024 * 1024 * 1024; // 16 GB
const MAX_RAMDISK_PERCENT: u64 = 15; // 15% of total physical RAM

/// Known Shader Cache directory markers permitted for RAMDisk redirection.
const SHADER_CACHE_ALLOWLIST_MARKERS: &[&str] = &[
    r"nvidia\dxcache",
    r"nvidia\glcache",
    r"amd\dxcache",
    r"amd\glcache",
    r"d3dscache",
    r"shadercache",
    r"saved\shaderdebuginfo",
    r"mesa_shader_cache",
    r"dx_cache",
    r"gl_cache",
];

/// Save-game / user-data directory markers that must NEVER be placed on volatile RAMDisk.
const SAVE_GAME_FORBIDDEN_MARKERS: &[&str] = &[
    r"saved games",
    r"savegames",
    r"savedata",
    r"\saves",
    r"my games",
    r"save_data",
];

#[derive(Debug, Error)]
pub enum RamDiskError {
    #[error("Insufficient physical RAM: {total_gb:.2} GB detected, minimum 16.00 GB required")]
    InsufficientRam { total_gb: f64 },

    #[error("Requested RAMDisk size ({requested_mb} MB) exceeds 15% safety cap ({max_mb} MB)")]
    ExceedsSafetyCap { requested_mb: u64, max_mb: u64 },

    #[error("Path is not in the Shader Cache allowlist (Save Game dirs are strictly forbidden): {0}")]
    NotInShaderAllowlist(PathBuf),

    #[error("Invalid drive letter or mount point: {0}")]
    InvalidMountPoint(PathBuf),

    #[error("imdisk.exe failed (exit {code:?}): {message}")]
    ImDiskFailed { code: Option<i32>, message: String },

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RamGuardrailInfo {
    pub system_ram_mb: u64,
    pub max_allowed_mb: u64,
    pub eligible: bool,
}

fn current_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Checks system physical RAM (>= 16 GB) and computes the 15% maximum RAMDisk cap.
pub fn inspect_ram_guardrails() -> RamGuardrailInfo {
    let mut sys = System::new();
    sys.refresh_memory();
    let total_bytes = sys.total_memory();
    let system_ram_mb = total_bytes / (1024 * 1024);
    let max_allowed_mb = (system_ram_mb * MAX_RAMDISK_PERCENT) / 100;
    let eligible = total_bytes >= MIN_SYSTEM_RAM_BYTES;

    RamGuardrailInfo {
        system_ram_mb,
        max_allowed_mb,
        eligible,
    }
}

/// Validates that the system has >= 16 GB RAM and `size_mb <= 15%` of total RAM.
pub fn validate_ram_guardrails(size_mb: u64) -> Result<RamGuardrailInfo, RamDiskError> {
    let info = inspect_ram_guardrails();
    if !info.eligible {
        return Err(RamDiskError::InsufficientRam {
            total_gb: info.system_ram_mb as f64 / 1024.0,
        });
    }
    if size_mb == 0 || size_mb > info.max_allowed_mb {
        return Err(RamDiskError::ExceedsSafetyCap {
            requested_mb: size_mb,
            max_mb: info.max_allowed_mb,
        });
    }
    Ok(info)
}

/// Enforces that a target path is strictly a Shader Cache folder and never a Save Game folder.
pub fn validate_shader_cache_path(path: &Path) -> Result<(), RamDiskError> {
    let normalized = path.to_string_lossy().to_lowercase().replace('/', "\\");

    if SAVE_GAME_FORBIDDEN_MARKERS
        .iter()
        .any(|marker| normalized.contains(marker))
    {
        return Err(RamDiskError::NotInShaderAllowlist(path.to_path_buf()));
    }

    let allowed = SHADER_CACHE_ALLOWLIST_MARKERS
        .iter()
        .any(|marker| normalized.contains(marker));

    if !allowed {
        return Err(RamDiskError::NotInShaderAllowlist(path.to_path_buf()));
    }

    Ok(())
}

/// Extracts a Windows drive letter (`"R:"`) from `mount_point` (e.g. `R:\` or `R:\ShaderCache`).
fn extract_drive_arg(mount_point: &Path) -> Result<String, RamDiskError> {
    if let Some(Component::Prefix(prefix)) = mount_point.components().next() {
        if let Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) = prefix.kind() {
            let ch = letter as char;
            if ch.is_ascii_alphabetic() {
                return Ok(format!("{}:", ch.to_ascii_uppercase()));
            }
        }
    }
    let raw = mount_point.to_string_lossy();
    let trimmed = raw.trim().trim_end_matches('\\').trim_end_matches(':');
    if trimmed.len() == 1 && trimmed.chars().all(|c| c.is_ascii_alphabetic()) {
        return Ok(format!("{}:", trimmed.to_ascii_uppercase()));
    }
    Err(RamDiskError::InvalidMountPoint(mount_point.to_path_buf()))
}

/// Computes used bytes in a directory tree (best-effort).
fn dir_size_bytes(path: &Path) -> u64 {
    let mut total = 0u64;
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_lowercase();
        if name == "system volume information" || name == "$recycle.bin" {
            continue;
        }
        let p = entry.path();
        if p.is_dir() {
            total += dir_size_bytes(&p);
        } else if let Ok(meta) = entry.metadata() {
            total += meta.len();
        }
    }
    total
}

/// Returns current RAMDisk status + system RAM guardrail info.
pub fn get_ramdisk_status(
    active_config: Option<&RamDiskConfig>,
    last_synced_at: Option<u64>,
) -> RamDiskStatus {
    let guardrails = inspect_ram_guardrails();
    match active_config {
        Some(cfg) if cfg.mount_point.exists() => {
            let used_mb = dir_size_bytes(&cfg.mount_point) / (1024 * 1024);
            RamDiskStatus {
                mounted: true,
                mount_point: Some(cfg.mount_point.clone()),
                size_mb: cfg.size_mb,
                used_mb,
                system_ram_mb: guardrails.system_ram_mb,
                max_allowed_mb: guardrails.max_allowed_mb,
                eligible: guardrails.eligible,
                last_synced_at,
            }
        }
        _ => RamDiskStatus {
            mounted: false,
            mount_point: active_config.map(|c| c.mount_point.clone()),
            size_mb: 0,
            used_mb: 0,
            system_ram_mb: guardrails.system_ram_mb,
            max_allowed_mb: guardrails.max_allowed_mb,
            eligible: guardrails.eligible,
            last_synced_at,
        },
    }
}

/// Mounts a volatile NTFS RAMDisk via `imdisk.exe` after validating RAM and Shader Cache guardrails,
/// then restores any persisted shader cache files from `config.backup_dir`.
pub fn mount_ramdisk(config: &RamDiskConfig) -> Result<RamDiskStatus, RamDiskError> {
    let guardrails = validate_ram_guardrails(config.size_mb)?;
    validate_shader_cache_path(&config.target_shader_dir)?;

    let drive = extract_drive_arg(&config.mount_point)?;
    let size_arg = format!("{}M", config.size_mb);

    info!(
        drive = %drive,
        size_mb = config.size_mb,
        system_ram_mb = guardrails.system_ram_mb,
        "Mounting RAMDisk via imdisk.exe"
    );

    let output = Command::new("imdisk.exe")
        .args([
            "-a",
            "-s",
            &size_arg,
            "-m",
            &drive,
            "-p",
            "/fs:ntfs /q /y",
        ])
        .output()?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        return Err(RamDiskError::ImDiskFailed {
            code: output.status.code(),
            message: if stderr.is_empty() { stdout } else { stderr },
        });
    }

    std::fs::create_dir_all(&config.mount_point)?;
    if config.backup_dir.exists() {
        let restored = copy_dir_recursive(&config.backup_dir, &config.mount_point)?;
        info!(
            files = restored,
            from = %config.backup_dir.display(),
            to = %config.mount_point.display(),
            "Restored persisted shader cache to RAMDisk"
        );
    }

    let used_mb = dir_size_bytes(&config.mount_point) / (1024 * 1024);
    Ok(RamDiskStatus {
        mounted: true,
        mount_point: Some(config.mount_point.clone()),
        size_mb: config.size_mb,
        used_mb,
        system_ram_mb: guardrails.system_ram_mb,
        max_allowed_mb: guardrails.max_allowed_mb,
        eligible: guardrails.eligible,
        last_synced_at: Some(current_epoch_secs()),
    })
}

/// Persists RAMDisk shader cache contents back to `backup_dir` on SSD/HDD.
/// Called on game exit, explicit IPC Sync, and `SERVICE_CONTROL_PRESHUTDOWN`.
pub fn sync_ramdisk(mount_point: &Path, backup_dir: &Path) -> Result<(u64, u64), RamDiskError> {
    if !mount_point.exists() {
        warn!(path = %mount_point.display(), "RAMDisk mount point does not exist; skipping sync");
        return Ok((0, current_epoch_secs()));
    }

    std::fs::create_dir_all(backup_dir)?;
    let files_synced = copy_dir_recursive(mount_point, backup_dir)?;
    let synced_at = current_epoch_secs();
    info!(
        files_synced,
        from = %mount_point.display(),
        to = %backup_dir.display(),
        "Synced RAMDisk shader cache to persistent storage"
    );
    Ok((files_synced, synced_at))
}

/// Syncs RAMDisk contents to `backup_dir` (if provided) and then unmounts via `imdisk.exe`.
pub fn unmount_ramdisk(
    mount_point: &Path,
    backup_dir: Option<&Path>,
    force: bool,
) -> Result<RamDiskStatus, RamDiskError> {
    let mut synced_at = None;
    if let Some(backup) = backup_dir {
        match sync_ramdisk(mount_point, backup) {
            Ok((_, ts)) => synced_at = Some(ts),
            Err(err) => {
                warn!(%err, "RAMDisk sync before unmount encountered an error");
                if !force {
                    return Err(err);
                }
            }
        }
    }

    let drive = extract_drive_arg(mount_point)?;
    let detach_flag = if force { "-D" } else { "-d" };

    let output = Command::new("imdisk.exe")
        .args([detach_flag, "-m", &drive])
        .output()?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        return Err(RamDiskError::ImDiskFailed {
            code: output.status.code(),
            message: if stderr.is_empty() { stdout } else { stderr },
        });
    }

    let guardrails = inspect_ram_guardrails();
    info!(drive = %drive, "Unmounted RAMDisk");

    Ok(RamDiskStatus {
        mounted: false,
        mount_point: None,
        size_mb: 0,
        used_mb: 0,
        system_ram_mb: guardrails.system_ram_mb,
        max_allowed_mb: guardrails.max_allowed_mb,
        eligible: guardrails.eligible,
        last_synced_at: synced_at,
    })
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<u64, std::io::Error> {
    std::fs::create_dir_all(dst)?;
    let mut count = 0u64;

    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let file_name = entry.file_name();
        let name_lower = file_name.to_string_lossy().to_lowercase();
        if name_lower == "system volume information" || name_lower == "$recycle.bin" {
            continue;
        }

        let src_path = entry.path();
        let dst_path = dst.join(&file_name);

        if src_path.is_dir() {
            count += copy_dir_recursive(&src_path, &dst_path)?;
        } else if src_path.is_file() {
            std::fs::copy(&src_path, &dst_path)?;
            count += 1;
        }
    }

    Ok(count)
}
