use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use thiserror::Error;

/// Named Pipe endpoint used for IPC between `ui_app.exe` and `tier_service.exe`.
pub const PIPE_NAME: &str = r"\\.\pipe\SmartTierIPC";

/// Minimum free space required on the target SSD drive (15 GB) so Windows remains healthy.
pub const MIN_SSD_FREE_SPACE_BYTES: u64 = 15 * 1024 * 1024 * 1024;

pub type Result<T> = std::result::Result<T, CoreError>;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    #[error("Path is blacklisted and cannot be tiered or compressed: {0}")]
    Blacklisted(PathBuf),

    #[error("File is currently locked by another process: {0}")]
    FileLocked(PathBuf),

    #[error("Symbolic link privilege denied (enable Windows Developer Mode or run as Administrator)")]
    SymlinkPrivilegeDenied,

    #[error("BLAKE3 checksum mismatch: expected {expected}, got {actual}")]
    ChecksumMismatch { expected: String, actual: String },

    #[error("File size mismatch: expected {expected} bytes, got {actual} bytes")]
    SizeMismatch { expected: u64, actual: u64 },

    #[error("Invalid journal state or transition: {0}")]
    InvalidState(String),

    #[error("Resource not found: {0}")]
    NotFound(String),

    #[error("{0}")]
    Other(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum CompressionAlgo {
    Xpress4k,
    #[default]
    Xpress8k,
    Xpress16k,
    Lzx,
    None,
}

impl CompressionAlgo {
    /// Returns the `/EXE:` algorithm flag for Windows `compact.exe`, or `None` if uncompressed.
    pub fn as_compact_arg(&self) -> Option<&'static str> {
        match self {
            CompressionAlgo::Xpress4k => Some("XPRESS4K"),
            CompressionAlgo::Xpress8k => Some("XPRESS8K"),
            CompressionAlgo::Xpress16k => Some("XPRESS16K"),
            CompressionAlgo::Lzx => Some("LZX"),
            CompressionAlgo::None => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TierStatus {
    #[default]
    OnHdd,
    Compressed(CompressionAlgo),
    BoostedOnSsd,
    Transferring,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum JournalOperation {
    Boost,
    Restore,
}

impl JournalOperation {
    pub fn as_str(&self) -> &'static str {
        match self {
            JournalOperation::Boost => "BOOST",
            JournalOperation::Restore => "RESTORE",
        }
    }

    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "BOOST" => Ok(JournalOperation::Boost),
            "RESTORE" => Ok(JournalOperation::Restore),
            other => Err(CoreError::InvalidState(format!(
                "unknown journal operation: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum JournalState {
    Init,
    Copying,
    Verified,
    BackupRenamed,
    SymlinkCreated,
    Completed,
    RolledBack,
}

impl JournalState {
    pub fn as_str(&self) -> &'static str {
        match self {
            JournalState::Init => "INIT",
            JournalState::Copying => "COPYING",
            JournalState::Verified => "VERIFIED",
            JournalState::BackupRenamed => "BACKUP_RENAMED",
            JournalState::SymlinkCreated => "SYMLINK_CREATED",
            JournalState::Completed => "COMPLETED",
            JournalState::RolledBack => "ROLLED_BACK",
        }
    }

    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "INIT" => Ok(JournalState::Init),
            "COPYING" => Ok(JournalState::Copying),
            "VERIFIED" => Ok(JournalState::Verified),
            "BACKUP_RENAMED" => Ok(JournalState::BackupRenamed),
            "SYMLINK_CREATED" => Ok(JournalState::SymlinkCreated),
            "COMPLETED" => Ok(JournalState::Completed),
            "ROLLED_BACK" => Ok(JournalState::RolledBack),
            other => Err(CoreError::InvalidState(format!(
                "unknown journal state: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalEntry {
    pub tx_id: String,
    pub source_path: PathBuf,
    pub target_path: PathBuf,
    pub operation: JournalOperation,
    pub state: JournalState,
    pub file_size: u64,
    pub blake3_hash: Option<String>,
    pub created_at: u64,
    pub updated_at: u64,
    pub last_accessed: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanConfig {
    pub min_size_bytes: u64,
    pub whitelist_extensions: Vec<String>,
    pub blacklist_extensions: Vec<String>,
    pub blacklist_dirs: Vec<String>,
}

impl Default for ScanConfig {
    fn default() -> Self {
        Self {
            // 100 MB default threshold from SPEC.md
            min_size_bytes: 100 * 1024 * 1024,
            whitelist_extensions: vec![
                // Gaming Assets
                ".pak".into(),
                ".vpk".into(),
                ".archive".into(),
                ".ucas".into(),
                ".utoc".into(),
                ".cas".into(),
                ".ba2".into(),
                ".bsa".into(),
                ".big".into(),
                ".pck".into(),
                ".obb".into(),
                ".bundle".into(),
                ".assets".into(),
                ".unity3d".into(),
                ".resource".into(),
                ".grp".into(),
                ".chk".into(),
                ".bin".into(),
                ".blk".into(),
                ".bank".into(),
                ".cpk".into(),
                ".awb".into(),
                ".usm".into(),
                ".dat".into(),
                // Video Editing Media
                ".mp4".into(),
                ".mov".into(),
                ".mkv".into(),
                ".mxf".into(),
                ".braw".into(),
                ".r3d".into(),
                ".wav".into(),
                ".avi".into(),
            ],
            blacklist_extensions: vec![
                ".exe".into(),
                ".dll".into(),
                ".sys".into(),
                ".bat".into(),
                ".cmd".into(),
                ".ps1".into(),
                ".ini".into(),
                ".cfg".into(),
                ".json".into(),
                ".xml".into(),
                ".manifest".into(),
            ],
            blacklist_dirs: vec![
                "EasyAntiCheat".into(),
                "BattlEye".into(),
                "Vanguard".into(),
                "GameGuard".into(),
                "Binaries".into(),
                "Engine".into(),
                "Redist".into(),
                "_CommonRedist".into(),
                ".git".into(),
            ],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScannedAsset {
    pub path: PathBuf,
    pub relative_path: PathBuf,
    pub size_bytes: u64,
    pub extension: String,
    pub status: TierStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectItem {
    pub id: String,
    pub name: String,
    pub root_path: PathBuf,
    pub total_size_bytes: u64,
    pub tiered_size_bytes: u64,
    pub asset_count: usize,
    pub status: TierStatus,
    pub last_accessed: u64,
    pub exe_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct DashboardStats {
    pub hdd_total_bytes: u64,
    pub hdd_free_bytes: u64,
    pub ssd_quota_bytes: u64,
    pub ssd_used_bytes: u64,
    pub tbw_bytes: u64,
    pub active_boosted_projects: usize,
    pub symlink_privilege_ok: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RamDiskConfig {
    pub mount_point: PathBuf,
    pub size_mb: u64,
    pub target_shader_dir: PathBuf,
    pub backup_dir: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct RamDiskStatus {
    pub mounted: bool,
    pub mount_point: Option<PathBuf>,
    pub size_mb: u64,
    pub used_mb: u64,
    pub system_ram_mb: u64,
    pub max_allowed_mb: u64,
    pub eligible: bool,
    pub last_synced_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct RecoveryReport {
    pub total_incomplete: usize,
    pub rolled_back: usize,
    pub completed: usize,
    pub errors: Vec<String>,
    pub entries: Vec<JournalEntry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CacheValidationStatus {
    Healthy,
    PatchedOnSource,
    BrokenSymlink,
    TargetModified,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheValidationItem {
    pub tx_id: String,
    pub source_path: PathBuf,
    pub target_path: PathBuf,
    pub status: CacheValidationStatus,
    pub cleaned_stale_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct CacheValidationReport {
    pub checked_count: usize,
    pub healthy_count: usize,
    pub patched_count: usize,
    pub broken_count: usize,
    pub modified_count: usize,
    pub cleaned_bytes: u64,
    pub items: Vec<CacheValidationItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", content = "payload")]
pub enum IpcRequest {
    Ping,
    CheckSymlinkPrivilege,
    GetDashboardStats,
    ScanDirectory {
        root: PathBuf,
        config: ScanConfig,
    },
    BoostFile {
        source_path: PathBuf,
        target_path: PathBuf,
    },
    RestoreFile {
        source_path: PathBuf,
        target_path: PathBuf,
    },
    CompressFile {
        path: PathBuf,
        algo: CompressionAlgo,
    },
    RecoverJournal,
    GetRamDiskStatus,
    MountRamDisk(RamDiskConfig),
    UnmountRamDisk {
        mount_point: PathBuf,
        backup_dir: Option<PathBuf>,
    },
    SyncRamDisk {
        mount_point: PathBuf,
        backup_dir: PathBuf,
    },
    UpdateConfig {
        ssd_cache_dir: PathBuf,
        ssd_quota_bytes: u64,
        cooldown_secs: u64,
        pinned_roots: Vec<PathBuf>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", content = "data")]
pub enum IpcResponse {
    Ok,
    Pong,
    SymlinkPrivilege(bool),
    DashboardStats(DashboardStats),
    ScanResult(Vec<ScannedAsset>),
    BoostResult(JournalEntry),
    RestoreResult(JournalEntry),
    Compressed {
        path: PathBuf,
        algo: CompressionAlgo,
    },
    RecoveryReport(RecoveryReport),
    RamDiskStatus(RamDiskStatus),
    Error {
        code: String,
        message: String,
    },
}
