use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::journal::{backup_path, restore_tmp_path, tmp_copy_path, JournalDb};
use crate::models::{
    CoreError, JournalEntry, JournalOperation, JournalState, Result, ScanConfig,
};
use crate::scanner::is_blacklisted;

const COPY_BUF_SIZE: usize = 256 * 1024;
static PROBE_SEQ: AtomicU64 = AtomicU64::new(1);

/// Creates a file symbolic link at `link` pointing to `target`.
///
/// On Windows, tries creating a standard privileged symlink first (`SYMBOLIC_LINK_FLAGS(0)`)
/// so elevated processes produce trusted symlinks, and falls back to
/// `SYMBOLIC_LINK_FLAG_ALLOW_UNPRIVILEGED_CREATE` on `ERROR_PRIVILEGE_NOT_HELD` (1314).
#[cfg(windows)]
fn create_file_symlink(link: &Path, target: &Path) -> std::io::Result<()> {
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::{
        CreateSymbolicLinkW, SYMBOLIC_LINK_FLAGS, SYMBOLIC_LINK_FLAG_ALLOW_UNPRIVILEGED_CREATE,
    };

    let link_w = HSTRING::from(link.as_os_str());
    let target_w = HSTRING::from(target.as_os_str());

    // SAFETY: `link_w` and `target_w` are valid null-terminated UTF-16 strings for the call duration.
    let ok = unsafe { CreateSymbolicLinkW(&link_w, &target_w, SYMBOLIC_LINK_FLAGS(0)) };
    if ok.as_bool() {
        return Ok(());
    }

    let first_err = std::io::Error::last_os_error();
    if first_err.raw_os_error() == Some(1314) {
        // SAFETY: `link_w` and `target_w` are valid null-terminated UTF-16 strings for the call duration.
        let ok_unpriv = unsafe {
            CreateSymbolicLinkW(
                &link_w,
                &target_w,
                SYMBOLIC_LINK_FLAG_ALLOW_UNPRIVILEGED_CREATE,
            )
        };
        if ok_unpriv.as_bool() {
            return Ok(());
        }
        return Err(std::io::Error::last_os_error());
    }

    Err(first_err)
}

#[cfg(not(windows))]
fn create_file_symlink(link: &Path, target: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

/// Atomically replaces `dst` with `src` using `MoveFileExW(MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)`
/// so there is never a window where `dst` is missing on disk.
#[cfg(windows)]
fn replace_file_atomically(src: &Path, dst: &Path) -> std::io::Result<()> {
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };

    let src_w = HSTRING::from(src.as_os_str());
    let dst_w = HSTRING::from(dst.as_os_str());
    // SAFETY: `src_w` and `dst_w` are valid null-terminated UTF-16 strings for the call duration.
    unsafe {
        MoveFileExW(
            &src_w,
            &dst_w,
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    }
    .map_err(|_| std::io::Error::last_os_error())
}

#[cfg(not(windows))]
fn replace_file_atomically(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::rename(src, dst)
}

/// Checks whether the current process has permission to create NTFS symbolic links
/// (either via `SeCreateSymbolicLinkPrivilege` or Windows Developer Mode).
pub fn check_symlink_privilege() -> bool {
    let seq = PROBE_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let probe_dir = std::env::temp_dir().join(format!("tierbolt_sym_probe_{pid}_{seq}"));
    if fs::create_dir_all(&probe_dir).is_err() {
        return false;
    }

    let target = probe_dir.join("target.tmp");
    let link = probe_dir.join("link.tmp");
    let created_target = File::create(&target).is_ok();
    let ok = if created_target {
        create_file_symlink(&link, &target).is_ok()
    } else {
        false
    };

    let _ = fs::remove_dir_all(&probe_dir);
    ok
}

/// Performs a 0-byte pre-flight symlink creation and traversal test between `src_dir` and `dst_dir`
/// before any multi-GB file copy or journal transaction begins.
fn preflight_symlink_check(src_dir: &Path, dst_dir: &Path) -> Result<()> {
    if !dst_dir.as_os_str().is_empty() {
        fs::create_dir_all(dst_dir)?;
    }

    let seq = PROBE_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let probe_target = dst_dir.join(format!(".tierbolt_probe_target_{pid}_{seq}"));
    let probe_link = src_dir.join(format!(".tierbolt_probe_link_{pid}_{seq}"));

    File::create(&probe_target)?;

    if let Err(err) = create_file_symlink(&probe_link, &probe_target) {
        let _ = fs::remove_file(&probe_link);
        let _ = fs::remove_file(&probe_target);
        #[cfg(windows)]
        if err.raw_os_error() == Some(1314) {
            return Err(CoreError::SymlinkPrivilegeDenied);
        }
        return Err(CoreError::Io(err));
    }

    let open_err = File::open(&probe_link).err();
    let _ = fs::remove_file(&probe_link);
    let _ = fs::remove_file(&probe_target);

    if let Some(err) = open_err {
        #[cfg(windows)]
        if err.raw_os_error() == Some(448) {
            return Err(CoreError::InvalidState(format!(
                "Windows blocked symlink traversal (os error 448 / untrusted mount point) between '{}' and '{}' — run TierBolt and the game with matching privilege level or check folder ownership",
                src_dir.display(),
                dst_dir.display()
            )));
        }
        return Err(CoreError::Io(err));
    }

    Ok(())
}

/// Opens `path` with exclusive access (`FILE_SHARE_NONE` on Windows) to ensure no other
/// process (e.g., a running game or Steam updater) holds a handle to it.
fn open_exclusive_read(path: &Path) -> Result<File> {
    let mut opts = OpenOptions::new();
    opts.read(true);

    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_SHARE_NONE = 0
        opts.share_mode(0);
    }

    opts.open(path).map_err(|err| {
        #[cfg(windows)]
        if matches!(err.raw_os_error(), Some(32) | Some(33)) {
            return CoreError::FileLocked(path.to_path_buf());
        }
        if err.kind() == std::io::ErrorKind::WouldBlock {
            CoreError::FileLocked(path.to_path_buf())
        } else {
            CoreError::Io(err)
        }
    })
}

/// Stream-copies from an open `src_file` to `dst_path`, returning `(bytes_copied, blake3_hex)`.
fn stream_copy_and_hash(src_file: &mut File, dst_path: &Path) -> Result<(u64, String)> {
    if let Some(parent) = dst_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let mut dst_file = File::create(dst_path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; COPY_BUF_SIZE];
    let mut total: u64 = 0;

    loop {
        let n = src_file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        let chunk = &buf[..n];
        hasher.update(chunk);
        dst_file.write_all(chunk)?;
        total += n as u64;
    }

    dst_file.flush()?;
    dst_file.sync_all()?;

    Ok((total, hasher.finalize().to_hex().to_string()))
}

/// Computes `(file_size, blake3_hex)` by streaming `path`.
fn hash_file(path: &Path) -> Result<(u64, String)> {
    let mut file = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; COPY_BUF_SIZE];
    let mut total: u64 = 0;

    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }

    Ok((total, hasher.finalize().to_hex().to_string()))
}

/// Atomically tiers a file from HDD (`src`) to SSD (`dst`) via an NTFS symbolic link,
/// logging every state transition to the SQLite Write-Ahead Journal (`journal`).
pub fn boost_file(journal: &JournalDb, src: &Path, dst: &Path) -> Result<JournalEntry> {
    if is_blacklisted(src, &ScanConfig::default()) {
        return Err(CoreError::Blacklisted(src.to_path_buf()));
    }
    let src_meta = fs::symlink_metadata(src).map_err(|_| {
        CoreError::NotFound(format!("source file does not exist: {}", src.display()))
    })?;
    if src_meta.file_type().is_symlink() {
        return Err(CoreError::InvalidState(format!(
            "source file is already a symbolic link: {}",
            src.display()
        )));
    }
    if fs::symlink_metadata(dst).is_ok() {
        return Err(CoreError::InvalidState(format!(
            "target cache path already exists: {}",
            dst.display()
        )));
    }

    // 1. Exclusive lock check (FILE_SHARE_NONE)
    let mut src_handle = open_exclusive_read(src)?;
    let expected_size = src_handle.metadata()?.len();

    // 1b. 0-byte pre-flight symlink & mount-point traversal check (avoids wasted SSD TBW)
    let src_parent = src.parent().unwrap_or_else(|| Path::new(""));
    let dst_parent = dst.parent().unwrap_or_else(|| Path::new(""));
    preflight_symlink_check(src_parent, dst_parent)?;

    // 2. INIT
    let mut entry = journal.begin_transaction(src, dst, JournalOperation::Boost, expected_size)?;

    // 3. COPYING -> target_path.tmp_copy
    let tmp_dst = tmp_copy_path(dst);
    journal.update_state(&entry.tx_id, JournalState::Copying, None)?;
    let (copied_size, src_hash) = match stream_copy_and_hash(&mut src_handle, &tmp_dst) {
        Ok(res) => res,
        Err(err) => {
            let _ = fs::remove_file(&tmp_dst);
            let _ = journal.update_state(&entry.tx_id, JournalState::RolledBack, None);
            return Err(err);
        }
    };

    // Release exclusive lock handle before rename/verification steps.
    drop(src_handle);

    if copied_size != expected_size {
        let _ = fs::remove_file(&tmp_dst);
        let _ = journal.update_state(&entry.tx_id, JournalState::RolledBack, None);
        return Err(CoreError::SizeMismatch {
            expected: expected_size,
            actual: copied_size,
        });
    }

    // 4. VERIFIED: re-hash SSD copy to guarantee on-disk integrity, then rename tmp_copy -> dst
    let (verified_size, dst_hash) = hash_file(&tmp_dst)?;
    if verified_size != expected_size {
        let _ = fs::remove_file(&tmp_dst);
        let _ = journal.update_state(&entry.tx_id, JournalState::RolledBack, None);
        return Err(CoreError::SizeMismatch {
            expected: expected_size,
            actual: verified_size,
        });
    }
    if dst_hash != src_hash {
        let _ = fs::remove_file(&tmp_dst);
        let _ = journal.update_state(&entry.tx_id, JournalState::RolledBack, None);
        return Err(CoreError::ChecksumMismatch {
            expected: src_hash,
            actual: dst_hash,
        });
    }

    fs::rename(&tmp_dst, dst)?;
    journal.update_state(&entry.tx_id, JournalState::Verified, Some(&src_hash))?;
    entry.blake3_hash = Some(src_hash);

    // 5. BACKUP_RENAMED: src -> src.tier_bak
    let bak = backup_path(src);
    if let Err(err) = fs::rename(src, &bak) {
        let _ = fs::remove_file(dst);
        let _ = journal.update_state(&entry.tx_id, JournalState::RolledBack, None);
        return Err(CoreError::Io(err));
    }
    journal.update_state(&entry.tx_id, JournalState::BackupRenamed, None)?;

    // 6. SYMLINK_CREATED: CreateSymbolicLinkW at `src` -> `dst`
    if let Err(err) = create_file_symlink(src, dst) {
        let _ = fs::rename(&bak, src);
        let _ = fs::remove_file(dst);
        let _ = journal.update_state(&entry.tx_id, JournalState::RolledBack, None);
        #[cfg(windows)]
        if err.raw_os_error() == Some(1314) {
            return Err(CoreError::SymlinkPrivilegeDenied);
        }
        return Err(CoreError::Io(err));
    }
    journal.update_state(&entry.tx_id, JournalState::SymlinkCreated, None)?;

    // 7. COMPLETED: verify symlink resolves and is readable, then remove .tier_bak
    if let Err(err) = File::open(src) {
        let _ = fs::remove_file(src);
        let _ = fs::rename(&bak, src);
        let _ = fs::remove_file(dst);
        let _ = journal.update_state(&entry.tx_id, JournalState::RolledBack, None);
        return Err(CoreError::Io(err));
    }
    fs::remove_file(&bak)?;
    journal.update_state(&entry.tx_id, JournalState::Completed, None)?;

    entry.state = JournalState::Completed;
    Ok(entry)
}

/// Atomically restores/evicts a tiered file from SSD (`dst`) back to HDD (`src`),
/// removing the symbolic link and reclaiming the SSD cache file.
pub fn restore_file(journal: &JournalDb, src: &Path, dst: &Path) -> Result<JournalEntry> {
    if !dst.exists() {
        return Err(CoreError::NotFound(format!(
            "cached SSD file does not exist: {}",
            dst.display()
        )));
    }

    let mut ssd_handle = open_exclusive_read(dst)?;
    let expected_size = ssd_handle.metadata()?.len();

    // 1. INIT
    let mut entry = journal.begin_transaction(src, dst, JournalOperation::Restore, expected_size)?;

    // 2. COPYING -> src.tier_restore
    let restore_tmp = restore_tmp_path(src);
    journal.update_state(&entry.tx_id, JournalState::Copying, None)?;
    let (copied_size, ssd_hash) = match stream_copy_and_hash(&mut ssd_handle, &restore_tmp) {
        Ok(res) => res,
        Err(err) => {
            let _ = fs::remove_file(&restore_tmp);
            let _ = journal.update_state(&entry.tx_id, JournalState::RolledBack, None);
            return Err(err);
        }
    };
    drop(ssd_handle);

    if copied_size != expected_size {
        let _ = fs::remove_file(&restore_tmp);
        let _ = journal.update_state(&entry.tx_id, JournalState::RolledBack, None);
        return Err(CoreError::SizeMismatch {
            expected: expected_size,
            actual: copied_size,
        });
    }

    // 3. VERIFIED: verify restored copy integrity against SSD source
    let (verified_size, restore_hash) = hash_file(&restore_tmp)?;
    if verified_size != expected_size {
        let _ = fs::remove_file(&restore_tmp);
        let _ = journal.update_state(&entry.tx_id, JournalState::RolledBack, None);
        return Err(CoreError::SizeMismatch {
            expected: expected_size,
            actual: verified_size,
        });
    }
    if restore_hash != ssd_hash {
        let _ = fs::remove_file(&restore_tmp);
        let _ = journal.update_state(&entry.tx_id, JournalState::RolledBack, None);
        return Err(CoreError::ChecksumMismatch {
            expected: ssd_hash,
            actual: restore_hash,
        });
    }
    journal.update_state(&entry.tx_id, JournalState::Verified, Some(&ssd_hash))?;
    entry.blake3_hash = Some(ssd_hash);

    // 4. Atomically replace `src` (symlink or file) with `.tier_restore`
    replace_file_atomically(&restore_tmp, src)?;

    // 5. Mark COMPLETED & deactivate boost before reclaiming SSD cache file so transient remove errors never trigger rollback
    journal.update_state(&entry.tx_id, JournalState::Completed, None)?;
    journal.deactivate_boost(src)?;
    let _ = fs::remove_file(dst);

    entry.state = JournalState::Completed;
    Ok(entry)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    static MOVER_TEST_SEQ: AtomicU64 = AtomicU64::new(0);

    struct TempDirGuard {
        path: PathBuf,
    }

    impl TempDirGuard {
        fn new(prefix: &str) -> Self {
            let id = MOVER_TEST_SEQ.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "tierbolt_mover_{}_{}_{}",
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

    fn write_bytes(path: &Path, data: &[u8]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        let mut f = File::create(path).expect("create file");
        f.write_all(data).expect("write bytes");
    }

    #[test]
    fn boost_rejects_existing_target_file() {
        let temp = TempDirGuard::new("existing_target");
        let db = JournalDb::open(temp.path.join("journal.db")).expect("open db");
        let src = temp.path.join("hdd/pak0.pak");
        let dst = temp.path.join("ssd/pak0.pak");
        write_bytes(&src, b"hdd-data");
        write_bytes(&dst, b"existing-ssd-data");

        let err = boost_file(&db, &src, &dst).expect_err("should reject existing target");
        assert!(matches!(err, CoreError::InvalidState(_)));
    }

    #[test]
    fn boost_and_restore_roundtrip_and_reject_reboost() {
        if !check_symlink_privilege() {
            return;
        }
        let temp = TempDirGuard::new("roundtrip");
        let db = JournalDb::open(temp.path.join("journal.db")).expect("open db");
        let src = temp.path.join("hdd/pakchunk0.pak");
        let dst = temp.path.join("ssd/pakchunk0.pak");
        let payload = b"tierbolt-blake3-verified-asset-payload";
        write_bytes(&src, payload);

        let boosted = boost_file(&db, &src, &dst).expect("boost");
        assert_eq!(boosted.state, JournalState::Completed);
        assert!(fs::symlink_metadata(&src)
            .expect("meta")
            .file_type()
            .is_symlink());
        assert_eq!(fs::read(&src).expect("read through symlink"), payload);

        // Re-boosting a symlink must be rejected
        let reboost_dst = temp.path.join("ssd/pakchunk0_dup.pak");
        let err = boost_file(&db, &src, &reboost_dst).expect_err("should reject symlink source");
        assert!(matches!(err, CoreError::InvalidState(_)));

        // Restore must atomically replace symlink with real file and delete SSD copy
        let restored = restore_file(&db, &src, &dst).expect("restore");
        assert_eq!(restored.state, JournalState::Completed);
        assert!(!fs::symlink_metadata(&src)
            .expect("meta after restore")
            .file_type()
            .is_symlink());
        assert!(!dst.exists());
        assert_eq!(fs::read(&src).expect("read restored"), payload);
    }
}
