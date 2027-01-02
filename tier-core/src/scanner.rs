use std::fs;
use std::path::{Component, Path};

use crate::models::{CoreError, Result, ScanConfig, ScannedAsset, TierStatus};

/// Normalizes an extension string to lowercase with a leading dot (e.g., `"pak"` -> `".pak"`).
fn normalize_ext(ext: &str) -> String {
    let lower = ext.trim().to_ascii_lowercase();
    if lower.starts_with('.') {
        lower
    } else {
        format!(".{lower}")
    }
}

/// Extracts the normalized lowercase extension (with leading dot) from a path, if present.
fn path_extension(path: &Path) -> Option<String> {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{}", e.to_ascii_lowercase()))
}

/// Returns `true` if `dir_name` matches any protected directory in `config.blacklist_dirs` (case-insensitive).
fn is_blacklisted_dir_name(dir_name: &str, config: &ScanConfig) -> bool {
    config
        .blacklist_dirs
        .iter()
        .any(|blocked| blocked.eq_ignore_ascii_case(dir_name))
}

/// Validates that a user/IPC-supplied path is safe for TierBolt operations:
/// - Non-empty
/// - No `..` parent traversal
/// - No UNC (`\\server\share`) or verbatim (`\\?\`) prefixes
/// - Not targeting Windows OS system directories (`\Windows`, `\System32`, `\SysWOW64`, `\ProgramData\Microsoft`)
pub fn validate_safe_path(path: &Path) -> Result<()> {
    let raw = path.to_string_lossy();
    if raw.trim().is_empty() {
        return Err(CoreError::InvalidState("path cannot be empty".to_string()));
    }
    if raw.starts_with(r"\\") || raw.starts_with("//") {
        return Err(CoreError::InvalidState(format!(
            "UNC and verbatim paths are not allowed: {}",
            path.display()
        )));
    }
    if !path.is_absolute() {
        return Err(CoreError::InvalidState(format!(
            "relative paths are not allowed: {}",
            path.display()
        )));
    }
    for comp in path.components() {
        if matches!(comp, Component::ParentDir) {
            return Err(CoreError::InvalidState(format!(
                "parent traversal ('..') is not allowed: {}",
                path.display()
            )));
        }
    }
    let normalized = raw.replace('/', "\\").to_ascii_lowercase();
    for forbidden in [
        "\\windows\\",
        "\\system32\\",
        "\\syswow64\\",
        "\\programdata\\microsoft\\",
    ] {
        if normalized.contains(forbidden)
            || normalized.ends_with("\\windows")
            || normalized.ends_with("\\system32")
            || normalized.ends_with("\\syswow64")
            || normalized.ends_with("\\programdata\\microsoft")
        {
            return Err(CoreError::Blacklisted(path.to_path_buf()));
        }
    }
    Ok(())
}

/// Returns `true` if `path` is strictly excluded by `config.blacklist_dirs` or `config.blacklist_extensions`.
///
/// Blacklisted paths must NEVER be moved, symlinked, or compressed.
pub fn is_blacklisted(path: &Path, config: &ScanConfig) -> bool {
    for component in path.components() {
        if let Component::Normal(os_str) = component {
            if let Some(name) = os_str.to_str() {
                if is_blacklisted_dir_name(name, config) {
                    return true;
                }
            }
        }
    }

    if let Some(ext) = path_extension(path) {
        if config
            .blacklist_extensions
            .iter()
            .any(|blocked| normalize_ext(blocked) == ext)
        {
            return true;
        }
    }

    false
}

/// Returns `true` if `path` has an extension in `config.whitelist_extensions` (case-insensitive).
fn is_whitelisted(path: &Path, config: &ScanConfig) -> bool {
    let Some(ext) = path_extension(path) else {
        return false;
    };
    config
        .whitelist_extensions
        .iter()
        .any(|allowed| normalize_ext(allowed) == ext)
}

/// Recursively scans `root` using TierBolt's multi-layer filter:
/// 1. Strict Blacklist (skip protected directories and executable/config extensions).
/// 2. Whitelist (only target gaming/video extensions).
/// 3. Size threshold (`size_bytes >= config.min_size_bytes`).
/// 4. Largest-First sort order.
pub fn scan_directory(root: &Path, config: &ScanConfig) -> Result<Vec<ScannedAsset>> {
    if !root.exists() {
        return Err(CoreError::NotFound(format!(
            "scan root does not exist: {}",
            root.display()
        )));
    }
    if !root.is_dir() {
        return Err(CoreError::InvalidState(format!(
            "scan root is not a directory: {}",
            root.display()
        )));
    }

    let mut assets = Vec::new();
    let mut stack = vec![root.to_path_buf()];

    while let Some(dir) = stack.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(err) => {
                tracing::warn!(path = %dir.display(), error = %err, "skipping unreadable directory");
                continue;
            }
        };

        for entry_res in entries {
            let entry = match entry_res {
                Ok(e) => e,
                Err(err) => {
                    tracing::warn!(error = %err, "skipping unreadable directory entry");
                    continue;
                }
            };

            let path = entry.path();
            if is_blacklisted(&path, config) {
                continue;
            }

            let sym_meta = match fs::symlink_metadata(&path) {
                Ok(m) => m,
                Err(err) => {
                    tracing::warn!(path = %path.display(), error = %err, "skipping inaccessible path");
                    continue;
                }
            };

            if sym_meta.is_dir() {
                stack.push(path);
                continue;
            }

            if !is_whitelisted(&path, config) {
                continue;
            }

            let (size_bytes, status) = if sym_meta.file_type().is_symlink() {
                match fs::metadata(&path).or_else(|_| {
                    fs::read_link(&path).and_then(|target| {
                        let resolved = if target.is_relative() {
                            path.parent().map(|p| p.join(&target)).unwrap_or(target)
                        } else {
                            target
                        };
                        fs::metadata(resolved)
                    })
                }) {
                    Ok(target_meta) => (target_meta.len(), TierStatus::BoostedOnSsd),
                    Err(_) => continue,
                }
            } else {
                (sym_meta.len(), TierStatus::OnHdd)
            };

            if size_bytes < config.min_size_bytes {
                continue;
            }

            let relative_path = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
            let extension = path_extension(&path).unwrap_or_default();

            assets.push(ScannedAsset {
                path,
                relative_path,
                size_bytes,
                extension,
                status,
            });
        }
    }

    // Prioritize Largest-First when SSD cache quota is constrained.
    assets.sort_by(|a, b| {
        b.size_bytes
            .cmp(&a.size_bytes)
            .then_with(|| a.path.cmp(&b.path))
    });

    Ok(assets)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::io::Write;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDirGuard {
        path: PathBuf,
    }

    impl TempDirGuard {
        fn new(prefix: &str) -> Self {
            let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "tierbolt_scanner_{}_{}_{}",
                prefix,
                std::process::id(),
                id
            ));
            fs::create_dir_all(&path).expect("create temp dir");
            Self { path }
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn write_sized_file(path: &Path, size: usize) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent dir");
        }
        let mut f = File::create(path).expect("create file");
        let buf = vec![0xABu8; size];
        f.write_all(&buf).expect("write file");
    }

    #[test]
    fn blacklist_blocks_executables_configs_and_protected_dirs() {
        let cfg = ScanConfig::default();

        assert!(is_blacklisted(Path::new("Game/game.exe"), &cfg));
        assert!(is_blacklisted(Path::new("Game/KERNEL.DLL"), &cfg));
        assert!(is_blacklisted(Path::new("Game/config.json"), &cfg));
        assert!(is_blacklisted(Path::new("Game/EasyAntiCheat/big.pak"), &cfg));
        assert!(is_blacklisted(Path::new("Game/BattlEye/BEService.pak"), &cfg));
        assert!(is_blacklisted(Path::new("Game/Vanguard/vgk.pak"), &cfg));
        assert!(is_blacklisted(Path::new("Game/Binaries/Win64/data.pak"), &cfg));
        assert!(is_blacklisted(Path::new("Game/_CommonRedist/vcredist.mp4"), &cfg));
        assert!(is_blacklisted(Path::new("Video/.git/objects/pack.pak"), &cfg));

        assert!(!is_blacklisted(Path::new("Game/Content/Paks/pakchunk0.pak"), &cfg));
        assert!(!is_blacklisted(Path::new("Video/Footage/clip_01.braw"), &cfg));
    }

    #[test]
    fn scan_directory_applies_whitelist_blacklist_threshold_and_largest_first_sort() {
        let temp = TempDirGuard::new("multi_layer");
        let root = &temp.path;

        let cfg = ScanConfig {
            min_size_bytes: 1024,
            ..ScanConfig::default()
        };

        // Valid whitelisted files >= 1024 bytes
        let small_pak = root.join("Content/Paks/chunk0.pak");
        let large_mp4 = root.join("Cutscenes/intro.MP4");
        let exact_threshold = root.join("Content/Paks/exact.ucas");
        write_sized_file(&small_pak, 1500);
        write_sized_file(&large_mp4, 4096);
        write_sized_file(&exact_threshold, 1024);

        // Below threshold (must be excluded)
        write_sized_file(&root.join("Content/Paks/tiny.pak"), 1023);

        // Non-whitelisted extension (must be excluded)
        write_sized_file(&root.join("Saves/save01.sav"), 8192);

        // Blacklisted extension (must be excluded even if huge)
        write_sized_file(&root.join("Engine/game.exe"), 8192);
        write_sized_file(&root.join("Content/mod.dll"), 8192);

        // Protected directory containing whitelisted file (must be excluded)
        write_sized_file(&root.join("EasyAntiCheat/eac_data.pak"), 8192);
        write_sized_file(&root.join("Binaries/Win64/shader.pak"), 8192);

        let results = scan_directory(root, &cfg).expect("scan succeeds");

        assert_eq!(results.len(), 3);
        assert_eq!(results[0].path, large_mp4);
        assert_eq!(results[0].size_bytes, 4096);
        assert_eq!(results[0].extension, ".mp4");
        assert_eq!(results[0].status, TierStatus::OnHdd);

        assert_eq!(results[1].path, small_pak);
        assert_eq!(results[1].size_bytes, 1500);

        assert_eq!(results[2].path, exact_threshold);
        assert_eq!(results[2].size_bytes, 1024);
    }

    #[test]
    fn scan_directory_returns_not_found_for_missing_root() {
        let missing = PathBuf::from("C:/this_path_should_not_exist_tierbolt_test_99999");
        let err = scan_directory(&missing, &ScanConfig::default()).unwrap_err();
        assert!(matches!(err, CoreError::NotFound(_)));
    }

    #[test]
    fn validate_safe_path_rejects_traversal_unc_and_system_dirs() {
        assert!(validate_safe_path(Path::new(r"Z:\SteamLibrary\steamapps\common\Game")).is_ok());
        assert!(validate_safe_path(Path::new("")).is_err());
        assert!(validate_safe_path(Path::new(r"Z:\Games\..\Windows")).is_err());
        assert!(validate_safe_path(Path::new(r"\\server\share\game")).is_err());
        assert!(validate_safe_path(Path::new("//server/share/game")).is_err());
        assert!(validate_safe_path(Path::new("relative/game/path")).is_err());
        assert!(validate_safe_path(Path::new(r"\\?\C:\Games\Game")).is_err());
        assert!(validate_safe_path(Path::new(r"C:\Windows\System32\cmd.exe")).is_err());
        assert!(validate_safe_path(Path::new(r"C:\Windows")).is_err());
    }

    #[test]
    fn scan_directory_matches_modern_game_archives_chk_and_bin() {
        let temp = TempDirGuard::new("modern_archives");
        let root = &temp.path;

        let cfg = ScanConfig {
            min_size_bytes: 1024,
            ..ScanConfig::default()
        };

        let chk_file = root.join("Endfield_Data/StreamingAssets/VFS/chunk01.chk");
        let bin_file = root.join("content/pkg/assets.bin");
        write_sized_file(&chk_file, 2048);
        write_sized_file(&bin_file, 1536);

        let results = scan_directory(root, &cfg).expect("scan succeeds");
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].path, chk_file);
        assert_eq!(results[0].extension, ".chk");
        assert_eq!(results[1].path, bin_file);
        assert_eq!(results[1].extension, ".bin");
    }
}
