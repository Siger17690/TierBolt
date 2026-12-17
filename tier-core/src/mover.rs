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
#[cfg(windows)]
fn create_file_symlink(link: &Path, target: &Path) -> std::io::Result<()> {
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::{
        CreateSymbolicLinkW, SYMBOLIC_LINK_FLAG_ALLOW_UNPRIVILEGED_CREATE,
    };

    let link_w = HSTRING::from(link.as_os_str());
    let target_w = HSTRING::from(target.as_os_str());

    // SAFETY: `link_w` and `target_w` are valid null-terminated UTF-16 strings for the call duration.
    let ok = unsafe {
        CreateSymbolicLinkW(
            &link_w,
            &target_w,
            SYMBOLIC_LINK_FLAG_ALLOW_UNPRIVILEGED_CREATE,
        )
    };

    if ok.as_bool() {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(not(windows))]
fn create_file_symlink(link: &Path, target: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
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
    if !src.exists() {
        return Err(CoreError::NotFound(format!(
            "source file does not exist: {}",
            src.display()
        )));
    }

    // 1. Exclusive lock check (FILE_SHARE_NONE)
    let mut src_handle = open_exclusive_read(src)?;
    let expected_size = src_handle.metadata()?.len();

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

    // 4. Remove symlink on HDD (if present) and rename .tier_restore -> src
    if let Ok(meta) = fs::symlink_metadata(src) {
        if meta.file_type().is_symlink() {
            fs::remove_file(src)?;
        }
    }
    fs::rename(&restore_tmp, src)?;

    // 5. Reclaim SSD cache file and mark COMPLETED
    fs::remove_file(dst)?;
    journal.update_state(&entry.tx_id, JournalState::Completed, None)?;
    journal.deactivate_boost(src)?;

    entry.state = JournalState::Completed;
    Ok(entry)
}
