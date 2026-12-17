use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use tier_core::models::{CompressionAlgo, ScanConfig};
use tier_core::scanner::is_blacklisted;
use tracing::{debug, info, warn};

#[derive(Debug, Error)]
pub enum CompressionError {
    #[error("Path is blacklisted and cannot be compressed: {0}")]
    Blacklisted(PathBuf),

    #[error("Path does not exist: {0}")]
    NotFound(PathBuf),

    #[error("I/O error during compression: {0}")]
    Io(#[from] std::io::Error),

    #[error("compact.exe failed with exit code {code:?}: {stderr}")]
    CompactFailed { code: Option<i32>, stderr: String },

    #[allow(dead_code)]
    #[error("Windows DeviceIoControl FSCTL_SET_COMPRESSION failed: {0}")]
    IoctlFailed(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompressionResult {
    pub path: PathBuf,
    pub algo: CompressionAlgo,
    pub original_bytes: u64,
    pub compressed_bytes: u64,
    pub saved_bytes: u64,
    pub files_processed: u64,
    pub files_skipped_blacklist: u64,
}

/// Applies Windows Transparent Compression to a single file or directory.
///
/// Strictly enforces `tier_core::scanner::is_blacklisted` so `.exe`, `.dll`,
/// and Anti-Cheat directories are never compressed.
pub fn compress_path(
    target: &Path,
    algo: CompressionAlgo,
    scan_config: &ScanConfig,
) -> Result<CompressionResult, CompressionError> {
    if !target.exists() {
        return Err(CompressionError::NotFound(target.to_path_buf()));
    }

    if is_blacklisted(target, scan_config) {
        warn!(path = %target.display(), "Refusing to compress blacklisted path");
        return Err(CompressionError::Blacklisted(target.to_path_buf()));
    }

    if target.is_file() {
        compress_single_file(target, algo, scan_config)
    } else {
        compress_directory(target, algo, scan_config)
    }
}

fn compress_single_file(
    file: &Path,
    algo: CompressionAlgo,
    scan_config: &ScanConfig,
) -> Result<CompressionResult, CompressionError> {
    if is_blacklisted(file, scan_config) {
        return Err(CompressionError::Blacklisted(file.to_path_buf()));
    }

    let original_bytes = std::fs::metadata(file)?.len();

    match algo.as_compact_arg() {
        Some(flag) => {
            run_compact_command(file, &["/C", &format!("/EXE:{flag}")])?;
        }
        None => {
            // Decompress
            run_compact_command(file, &["/U"])?;
        }
    }

    let compressed_bytes = get_compressed_file_size(file).unwrap_or(original_bytes);
    let saved_bytes = original_bytes.saturating_sub(compressed_bytes);

    info!(
        path = %file.display(),
        ?algo,
        original_bytes,
        compressed_bytes,
        saved_bytes,
        "Compressed file"
    );

    Ok(CompressionResult {
        path: file.to_path_buf(),
        algo,
        original_bytes,
        compressed_bytes,
        saved_bytes,
        files_processed: 1,
        files_skipped_blacklist: 0,
    })
}

fn compress_directory(
    dir: &Path,
    algo: CompressionAlgo,
    scan_config: &ScanConfig,
) -> Result<CompressionResult, CompressionError> {
    let mut total_original = 0u64;
    let mut total_compressed = 0u64;
    let mut files_processed = 0u64;
    let mut files_skipped_blacklist = 0u64;

    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        let entries = match std::fs::read_dir(&current) {
            Ok(e) => e,
            Err(err) => {
                debug!(path = %current.display(), %err, "Skipping unreadable directory");
                continue;
            }
        };

        for entry in entries.flatten() {
            let path = entry.path();
            if is_blacklisted(&path, scan_config) {
                files_skipped_blacklist += 1;
                debug!(path = %path.display(), "Skipping blacklisted path during compression");
                continue;
            }

            if path.is_dir() {
                stack.push(path);
            } else if path.is_file() {
                match compress_single_file(&path, algo, scan_config) {
                    Ok(res) => {
                        total_original += res.original_bytes;
                        total_compressed += res.compressed_bytes;
                        files_processed += 1;
                    }
                    Err(CompressionError::Blacklisted(_)) => {
                        files_skipped_blacklist += 1;
                    }
                    Err(err) => {
                        warn!(path = %path.display(), %err, "Failed to compress file");
                    }
                }
            }
        }
    }

    Ok(CompressionResult {
        path: dir.to_path_buf(),
        algo,
        original_bytes: total_original,
        compressed_bytes: total_compressed,
        saved_bytes: total_original.saturating_sub(total_compressed),
        files_processed,
        files_skipped_blacklist,
    })
}

fn run_compact_command(target: &Path, args: &[&str]) -> Result<(), CompressionError> {
    let output = Command::new("compact.exe")
        .args(args)
        .arg(target)
        .output()?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        return Err(CompressionError::CompactFailed {
            code: output.status.code(),
            stderr: if stderr.is_empty() { stdout } else { stderr },
        });
    }
    Ok(())
}

/// Native Windows `DeviceIoControl(FSCTL_SET_COMPRESSION)` hook for standard NTFS
/// LZNT1 compression (or uncompressing). WOF algorithms (`XPRESS4K`/`8K`/`16K`/`LZX`)
/// use `compact.exe /EXE:<ALGO>`.
#[cfg(windows)]
#[allow(dead_code)]
pub fn set_ntfs_compression_ioctl(path: &Path, enable: bool) -> Result<(), CompressionError> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_BACKUP_SEMANTICS, FILE_GENERIC_READ,
        FILE_GENERIC_WRITE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::IO::DeviceIoControl;

    // FSCTL_SET_COMPRESSION = 0x0009C040
    const FSCTL_SET_COMPRESSION: u32 = 0x0009_C040;
    const COMPRESSION_FORMAT_NONE: u16 = 0x0000;
    const COMPRESSION_FORMAT_DEFAULT: u16 = 0x0001;

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let handle = CreateFileW(
            PCWSTR(wide.as_ptr()),
            FILE_GENERIC_READ.0 | FILE_GENERIC_WRITE.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL | FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
        .map_err(|e| CompressionError::IoctlFailed(e.to_string()))?;

        if handle == INVALID_HANDLE_VALUE {
            return Err(CompressionError::IoctlFailed(
                "CreateFileW returned INVALID_HANDLE_VALUE".to_string(),
            ));
        }

        let mut format: u16 = if enable {
            COMPRESSION_FORMAT_DEFAULT
        } else {
            COMPRESSION_FORMAT_NONE
        };
        let mut bytes_returned: u32 = 0;

        let res = DeviceIoControl(
            handle,
            FSCTL_SET_COMPRESSION,
            Some(&mut format as *mut u16 as *mut std::ffi::c_void),
            std::mem::size_of::<u16>() as u32,
            None,
            0,
            Some(&mut bytes_returned),
            None,
        );

        let _ = CloseHandle(handle);

        res.map_err(|e| CompressionError::IoctlFailed(e.to_string()))?;
    }

    Ok(())
}

#[cfg(not(windows))]
pub fn set_ntfs_compression_ioctl(_path: &Path, _enable: bool) -> Result<(), CompressionError> {
    Err(CompressionError::IoctlFailed(
        "FSCTL_SET_COMPRESSION is only supported on Windows".to_string(),
    ))
}

/// Queries the actual on-disk compressed size of a file using `GetCompressedFileSizeW`.
#[cfg(windows)]
pub fn get_compressed_file_size(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetCompressedFileSizeW;

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let mut high: u32 = 0;
        let low = GetCompressedFileSizeW(PCWSTR(wide.as_ptr()), Some(&mut high));
        if low == u32::MAX {
            None
        } else {
            Some(((high as u64) << 32) | (low as u64))
        }
    }
}

#[cfg(not(windows))]
pub fn get_compressed_file_size(path: &Path) -> Option<u64> {
    std::fs::metadata(path).ok().map(|m| m.len())
}
