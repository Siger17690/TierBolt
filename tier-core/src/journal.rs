use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension};

use crate::models::{
    CacheValidationItem, CacheValidationReport, CacheValidationStatus, CoreError, JournalEntry,
    JournalOperation, JournalState, RecoveryReport, Result,
};

static TX_SEQ: AtomicU64 = AtomicU64::new(1);

pub fn current_timestamp_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn generate_tx_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = TX_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("tx-{nanos}-{seq}")
}

/// Returns `<path>.tmp_copy` without altering the original extension.
pub fn tmp_copy_path(target: &Path) -> PathBuf {
    let mut os = target.as_os_str().to_os_string();
    os.push(".tmp_copy");
    PathBuf::from(os)
}

/// Returns `<path>.tier_bak` without altering the original extension.
pub fn backup_path(source: &Path) -> PathBuf {
    let mut os = source.as_os_str().to_os_string();
    os.push(".tier_bak");
    PathBuf::from(os)
}

/// Returns `<path>.tier_restore` without altering the original extension.
pub fn restore_tmp_path(source: &Path) -> PathBuf {
    let mut os = source.as_os_str().to_os_string();
    os.push(".tier_restore");
    PathBuf::from(os)
}

pub struct JournalDb {
    conn: Connection,
}

impl JournalDb {
    /// Opens (or creates) the SQLite Write-Ahead Journal at `db_path` with:
    /// `PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;`
    pub fn open(db_path: impl AsRef<Path>) -> Result<Self> {
        let path = db_path.as_ref();
        if path != Path::new(":memory:") {
            if let Some(parent) = path.parent() {
                if !parent.as_os_str().is_empty() {
                    fs::create_dir_all(parent)?;
                }
            }
        }

        let conn = Connection::open(path)?;
        conn.execute_batch(
            "
            PRAGMA journal_mode=WAL;
            PRAGMA synchronous=FULL;
            PRAGMA busy_timeout=5000;
            PRAGMA foreign_keys=ON;

            CREATE TABLE IF NOT EXISTS journal_entries (
                tx_id TEXT PRIMARY KEY,
                source_path TEXT NOT NULL,
                target_path TEXT NOT NULL,
                operation TEXT NOT NULL,
                state TEXT NOT NULL,
                file_size INTEGER NOT NULL DEFAULT 0,
                blake3_hash TEXT,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                last_accessed INTEGER NOT NULL,
                is_active INTEGER NOT NULL DEFAULT 1
            );

            CREATE INDEX IF NOT EXISTS idx_journal_state
                ON journal_entries(state);
            CREATE INDEX IF NOT EXISTS idx_journal_last_accessed
                ON journal_entries(last_accessed);
            ",
        )?;

        // Safe schema migration for existing DBs: track target modification time if absent.
        let _ = conn.execute("ALTER TABLE journal_entries ADD COLUMN target_mtime INTEGER;", []);

        Ok(Self { conn })
    }

    /// Inserts a new transaction in `JournalState::Init`.
    pub fn begin_transaction(
        &self,
        source_path: &Path,
        target_path: &Path,
        operation: JournalOperation,
        file_size: u64,
    ) -> Result<JournalEntry> {
        let now = current_timestamp_secs();
        let entry = JournalEntry {
            tx_id: generate_tx_id(),
            source_path: source_path.to_path_buf(),
            target_path: target_path.to_path_buf(),
            operation,
            state: JournalState::Init,
            file_size,
            blake3_hash: None,
            created_at: now,
            updated_at: now,
            last_accessed: now,
        };

        self.conn.execute(
            "INSERT INTO journal_entries (
                tx_id, source_path, target_path, operation, state,
                file_size, blake3_hash, created_at, updated_at, last_accessed, is_active
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 1)",
            params![
                entry.tx_id,
                entry.source_path.to_string_lossy().as_ref(),
                entry.target_path.to_string_lossy().as_ref(),
                entry.operation.as_str(),
                entry.state.as_str(),
                entry.file_size as i64,
                entry.blake3_hash,
                entry.created_at as i64,
                entry.updated_at as i64,
                entry.last_accessed as i64,
            ],
        )?;

        Ok(entry)
    }

    /// Transitions a transaction's state and optionally records its verified BLAKE3 hash.
    pub fn update_state(
        &self,
        tx_id: &str,
        state: JournalState,
        blake3_hash: Option<&str>,
    ) -> Result<()> {
        let now = current_timestamp_secs();
        let updated = match blake3_hash {
            Some(hash) => self.conn.execute(
                "UPDATE journal_entries
                 SET state = ?1, blake3_hash = ?2, updated_at = ?3
                 WHERE tx_id = ?4",
                params![state.as_str(), hash, now as i64, tx_id],
            )?,
            None => self.conn.execute(
                "UPDATE journal_entries
                 SET state = ?1, updated_at = ?2
                 WHERE tx_id = ?3",
                params![state.as_str(), now as i64, tx_id],
            )?,
        };

        if updated == 0 {
            return Err(CoreError::NotFound(format!(
                "journal transaction not found: {tx_id}"
            )));
        }
        Ok(())
    }

    /// Marks any active `BOOST` entries for `source_path` as inactive after a restore/evict.
    pub fn deactivate_boost(&self, source_path: &Path) -> Result<usize> {
        let count = self.conn.execute(
            "UPDATE journal_entries
             SET is_active = 0, updated_at = ?1
             WHERE source_path = ?2 AND operation = 'BOOST' AND is_active = 1",
            params![
                current_timestamp_secs() as i64,
                source_path.to_string_lossy().as_ref()
            ],
        )?;
        Ok(count)
    }

    /// Marks a specific transaction entry as inactive (e.g., when a game patch replaces the symlink).
    pub fn mark_entry_inactive(&self, tx_id: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE journal_entries
             SET is_active = 0, updated_at = ?1
             WHERE tx_id = ?2",
            params![current_timestamp_secs() as i64, tx_id],
        )?;
        Ok(())
    }

    /// Fast (< 1 ms per file) cache integrity check against game patches and broken symlinks.
    ///
    /// 1. If `source_path` exists and is no longer a symlink, a game patch overwrote it ->
    ///    delete the stale SSD copy at `target_path` and mark the journal entry inactive.
    /// 2. If `target_path` is missing -> `BrokenSymlink`.
    /// 3. If `target_path` size differs from `entry.file_size` -> `TargetModified`.
    pub fn validate_active_entries(&self) -> Result<CacheValidationReport> {
        let entries = self.list_active_boosted()?;
        let mut report = CacheValidationReport {
            checked_count: entries.len(),
            ..Default::default()
        };

        for entry in entries {
            let src_meta = fs::symlink_metadata(&entry.source_path);
            let is_patched = match &src_meta {
                Ok(meta) => !meta.file_type().is_symlink(),
                Err(_) => false,
            };

            if is_patched {
                let mut cleaned = 0u64;
                let mut target_removed = !entry.target_path.exists();
                if let Ok(tmeta) = fs::metadata(&entry.target_path) {
                    let len = tmeta.len();
                    if fs::remove_file(&entry.target_path).is_ok() {
                        cleaned = len;
                        target_removed = true;
                    }
                }
                if target_removed {
                    self.mark_entry_inactive(&entry.tx_id)?;
                }
                report.patched_count += 1;
                report.cleaned_bytes += cleaned;
                report.items.push(CacheValidationItem {
                    tx_id: entry.tx_id,
                    source_path: entry.source_path,
                    target_path: entry.target_path,
                    status: CacheValidationStatus::PatchedOnSource,
                    cleaned_stale_bytes: cleaned,
                });
                continue;
            }

            if src_meta.is_err() || !entry.target_path.exists() {
                report.broken_count += 1;
                report.items.push(CacheValidationItem {
                    tx_id: entry.tx_id,
                    source_path: entry.source_path,
                    target_path: entry.target_path,
                    status: CacheValidationStatus::BrokenSymlink,
                    cleaned_stale_bytes: 0,
                });
                continue;
            }

            match fs::metadata(&entry.target_path) {
                Ok(tmeta) if tmeta.len() != entry.file_size => {
                    report.modified_count += 1;
                    report.items.push(CacheValidationItem {
                        tx_id: entry.tx_id,
                        source_path: entry.source_path,
                        target_path: entry.target_path,
                        status: CacheValidationStatus::TargetModified,
                        cleaned_stale_bytes: 0,
                    });
                }
                Ok(_) => {
                    report.healthy_count += 1;
                }
                Err(_) => {
                    report.broken_count += 1;
                    report.items.push(CacheValidationItem {
                        tx_id: entry.tx_id,
                        source_path: entry.source_path,
                        target_path: entry.target_path,
                        status: CacheValidationStatus::BrokenSymlink,
                        cleaned_stale_bytes: 0,
                    });
                }
            }
        }

        Ok(report)
    }

    /// Updates `last_accessed` for active boosted entries matching `source_path` (or prefix).
    pub fn touch_last_accessed(&self, path_prefix: &Path, timestamp: u64) -> Result<usize> {
        let prefix = path_prefix.to_string_lossy();
        let pattern = format!("{prefix}%");
        let count = self.conn.execute(
            "UPDATE journal_entries
             SET last_accessed = ?1, updated_at = ?1
             WHERE is_active = 1 AND operation = 'BOOST' AND state = 'COMPLETED'
               AND (source_path = ?2 OR source_path LIKE ?3)",
            params![timestamp as i64, prefix.as_ref(), pattern],
        )?;
        Ok(count)
    }

    /// Fetches a single journal entry by `tx_id`.
    pub fn get_entry(&self, tx_id: &str) -> Result<Option<JournalEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT tx_id, source_path, target_path, operation, state,
                    file_size, blake3_hash, created_at, updated_at, last_accessed
             FROM journal_entries
             WHERE tx_id = ?1",
        )?;

        stmt.query_row(params![tx_id], Self::row_to_entry)
            .optional()
            .map_err(CoreError::from)
    }

    /// Lists all incomplete transactions (`state NOT IN ('COMPLETED', 'ROLLED_BACK')`).
    pub fn list_incomplete(&self) -> Result<Vec<JournalEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT tx_id, source_path, target_path, operation, state,
                    file_size, blake3_hash, created_at, updated_at, last_accessed
             FROM journal_entries
             WHERE state NOT IN ('COMPLETED', 'ROLLED_BACK')
             ORDER BY created_at ASC",
        )?;

        let rows = stmt.query_map([], Self::row_to_entry)?;
        let mut entries = Vec::new();
        for row in rows {
            entries.push(row?);
        }
        Ok(entries)
    }

    /// Lists active boosted files ordered by `last_accessed ASC` (Least Recently Used first).
    pub fn list_active_boosted(&self) -> Result<Vec<JournalEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT tx_id, source_path, target_path, operation, state,
                    file_size, blake3_hash, created_at, updated_at, last_accessed
             FROM journal_entries
             WHERE operation = 'BOOST' AND state = 'COMPLETED' AND is_active = 1
             ORDER BY last_accessed ASC",
        )?;

        let rows = stmt.query_map([], Self::row_to_entry)?;
        let mut entries = Vec::new();
        for row in rows {
            entries.push(row?);
        }
        Ok(entries)
    }

    /// Returns the total bytes currently tracked as active boosted files on SSD.
    pub fn total_boosted_bytes(&self) -> Result<u64> {
        let total: i64 = self.conn.query_row(
            "SELECT COALESCE(SUM(file_size), 0)
             FROM journal_entries
             WHERE operation = 'BOOST' AND state = 'COMPLETED' AND is_active = 1",
            [],
            |row| row.get(0),
        )?;
        Ok(total.max(0) as u64)
    }

    /// Startup Crash-Recovery Routine implementing `ARCHITECTURE.md` Section 2:
    /// - `INIT` / `COPYING`: delete `target_path.tmp_copy` (and `.tier_restore` if restore), mark `ROLLED_BACK`.
    /// - `VERIFIED` / `BACKUP_RENAMED`: if `source_path.tier_bak` exists, rename back to `source_path`; delete `target_path`; mark `ROLLED_BACK`.
    /// - `SYMLINK_CREATED`: verify `source_path` symlink and `target_path` are valid; if valid, delete `source_path.tier_bak` and mark `COMPLETED`; otherwise remove symlink, restore `source_path.tier_bak`, and mark `ROLLED_BACK`.
    pub fn recover_incomplete_transactions(&self) -> Result<RecoveryReport> {
        let incomplete = self.list_incomplete()?;
        let mut report = RecoveryReport {
            total_incomplete: incomplete.len(),
            ..Default::default()
        };

        for mut entry in incomplete {
            let res = self.recover_single(&mut entry);
            match res {
                Ok(JournalState::Completed) => {
                    report.completed += 1;
                    report.entries.push(entry);
                }
                Ok(JournalState::RolledBack) => {
                    report.rolled_back += 1;
                    report.entries.push(entry);
                }
                Ok(other) => {
                    report.errors.push(format!(
                        "tx {} ended in unexpected recovery state {:?}",
                        entry.tx_id, other
                    ));
                }
                Err(err) => {
                    report
                        .errors
                        .push(format!("tx {} recovery failed: {err}", entry.tx_id));
                }
            }
        }

        Ok(report)
    }

    fn recover_single(&self, entry: &mut JournalEntry) -> Result<JournalState> {
        match entry.state {
            JournalState::Init | JournalState::Copying => {
                let tmp = tmp_copy_path(&entry.target_path);
                if fs::symlink_metadata(&tmp).is_ok() {
                    fs::remove_file(&tmp)?;
                }
                let restore_tmp = restore_tmp_path(&entry.source_path);
                if fs::symlink_metadata(&restore_tmp).is_ok() {
                    fs::remove_file(&restore_tmp)?;
                }
                self.update_state(&entry.tx_id, JournalState::RolledBack, None)?;
                entry.state = JournalState::RolledBack;
                Ok(JournalState::RolledBack)
            }
            JournalState::Verified | JournalState::BackupRenamed => {
                let restore_tmp = restore_tmp_path(&entry.source_path);
                if entry.operation == JournalOperation::Restore {
                    let src_exists = fs::symlink_metadata(&entry.source_path).is_ok();
                    if !src_exists && fs::symlink_metadata(&restore_tmp).is_ok() {
                        fs::rename(&restore_tmp, &entry.source_path)?;
                        if fs::symlink_metadata(&entry.target_path).is_ok() {
                            let _ = fs::remove_file(&entry.target_path);
                        }
                        self.update_state(&entry.tx_id, JournalState::Completed, None)?;
                        let _ = self.deactivate_boost(&entry.source_path);
                        entry.state = JournalState::Completed;
                        return Ok(JournalState::Completed);
                    }
                    if fs::symlink_metadata(&restore_tmp).is_ok() {
                        fs::remove_file(&restore_tmp)?;
                    }
                    self.update_state(&entry.tx_id, JournalState::RolledBack, None)?;
                    entry.state = JournalState::RolledBack;
                    return Ok(JournalState::RolledBack);
                }

                let bak = backup_path(&entry.source_path);
                if fs::symlink_metadata(&bak).is_ok() {
                    if let Ok(meta) = fs::symlink_metadata(&entry.source_path) {
                        if meta.file_type().is_symlink() {
                            fs::remove_file(&entry.source_path)?;
                        }
                    }
                    if !entry.source_path.exists() {
                        fs::rename(&bak, &entry.source_path)?;
                    }
                }
                // Only remove the SSD target if the original HDD source is confirmed intact (not a symlink).
                let src_intact = fs::symlink_metadata(&entry.source_path)
                    .map(|m| !m.file_type().is_symlink())
                    .unwrap_or(false);
                if src_intact && fs::symlink_metadata(&entry.target_path).is_ok() {
                    fs::remove_file(&entry.target_path)?;
                }
                if fs::symlink_metadata(&restore_tmp).is_ok() {
                    fs::remove_file(&restore_tmp)?;
                }
                self.update_state(&entry.tx_id, JournalState::RolledBack, None)?;
                entry.state = JournalState::RolledBack;
                Ok(JournalState::RolledBack)
            }
            JournalState::SymlinkCreated => {
                let bak = backup_path(&entry.source_path);
                let symlink_valid = fs::symlink_metadata(&entry.source_path)
                    .map(|m| m.file_type().is_symlink())
                    .unwrap_or(false)
                    && fs::File::open(&entry.source_path).is_ok()
                    && entry.target_path.exists();

                if symlink_valid {
                    if fs::symlink_metadata(&bak).is_ok() {
                        fs::remove_file(&bak)?;
                    }
                    self.update_state(&entry.tx_id, JournalState::Completed, None)?;
                    entry.state = JournalState::Completed;
                    Ok(JournalState::Completed)
                } else {
                    let bak_exists = fs::symlink_metadata(&bak).is_ok();
                    if !bak_exists {
                        // Never delete `entry.target_path` if no `.tier_bak` exists: preserve the sole SSD copy!
                        return Err(CoreError::InvalidState(format!(
                            "cannot rollback {}: symlink invalid and .tier_bak missing; preserving SSD target {}",
                            entry.tx_id,
                            entry.target_path.display()
                        )));
                    }
                    if fs::symlink_metadata(&entry.source_path).is_ok() {
                        let _ = fs::remove_file(&entry.source_path);
                    }
                    fs::rename(&bak, &entry.source_path)?;
                    if fs::symlink_metadata(&entry.target_path).is_ok() {
                        let _ = fs::remove_file(&entry.target_path);
                    }
                    self.update_state(&entry.tx_id, JournalState::RolledBack, None)?;
                    entry.state = JournalState::RolledBack;
                    Ok(JournalState::RolledBack)
                }
            }
            JournalState::Completed | JournalState::RolledBack => Ok(entry.state),
        }
    }

    fn row_to_entry(row: &rusqlite::Row<'_>) -> rusqlite::Result<JournalEntry> {
        let source_str: String = row.get(1)?;
        let target_str: String = row.get(2)?;
        let op_str: String = row.get(3)?;
        let state_str: String = row.get(4)?;
        let file_size: i64 = row.get(5)?;
        let blake3_hash: Option<String> = row.get(6)?;
        let created_at: i64 = row.get(7)?;
        let updated_at: i64 = row.get(8)?;
        let last_accessed: i64 = row.get(9)?;

        let operation = JournalOperation::parse(&op_str).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(
                3,
                rusqlite::types::Type::Text,
                Box::new(e),
            )
        })?;
        let state = JournalState::parse(&state_str).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(
                4,
                rusqlite::types::Type::Text,
                Box::new(e),
            )
        })?;

        Ok(JournalEntry {
            tx_id: row.get(0)?,
            source_path: PathBuf::from(source_str),
            target_path: PathBuf::from(target_str),
            operation,
            state,
            file_size: file_size.max(0) as u64,
            blake3_hash,
            created_at: created_at.max(0) as u64,
            updated_at: updated_at.max(0) as u64,
            last_accessed: last_accessed.max(0) as u64,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDirGuard {
        path: PathBuf,
    }

    impl TempDirGuard {
        fn new(prefix: &str) -> Self {
            let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "tierbolt_journal_{}_{}_{}",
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

    fn write_text(path: &Path, content: &[u8]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        let mut f = fs::File::create(path).expect("create file");
        f.write_all(content).expect("write file");
    }

    #[test]
    fn opens_with_wal_and_synchronous_full() {
        let temp = TempDirGuard::new("wal");
        let db_path = temp.path.join("journal.db");
        let db = JournalDb::open(&db_path).expect("open db");

        let mode: String = db
            .conn
            .query_row("PRAGMA journal_mode;", [], |r| r.get(0))
            .expect("query journal_mode");
        let sync: i64 = db
            .conn
            .query_row("PRAGMA synchronous;", [], |r| r.get(0))
            .expect("query synchronous");

        assert_eq!(mode.to_ascii_lowercase(), "wal");
        // synchronous=FULL is 2 in SQLite
        assert_eq!(sync, 2);
    }

    #[test]
    fn crud_and_lru_queries_work() {
        let db = JournalDb::open(":memory:").expect("open in-memory db");
        let src1 = PathBuf::from(r"D:\Games\A\big1.pak");
        let dst1 = PathBuf::from(r"C:\Cache\A\big1.pak");
        let src2 = PathBuf::from(r"D:\Games\B\big2.pak");
        let dst2 = PathBuf::from(r"C:\Cache\B\big2.pak");

        let tx1 = db
            .begin_transaction(&src1, &dst1, JournalOperation::Boost, 1000)
            .expect("begin tx1");
        let tx2 = db
            .begin_transaction(&src2, &dst2, JournalOperation::Boost, 2000)
            .expect("begin tx2");

        db.update_state(&tx1.tx_id, JournalState::Completed, Some("hash1"))
            .expect("complete tx1");
        db.update_state(&tx2.tx_id, JournalState::Completed, Some("hash2"))
            .expect("complete tx2");

        // Touch tx1 to be newer than tx2
        db.touch_last_accessed(&src2, 100).expect("touch tx2");
        db.touch_last_accessed(&src1, 500).expect("touch tx1");

        let boosted = db.list_active_boosted().expect("list boosted");
        assert_eq!(boosted.len(), 2);
        assert_eq!(boosted[0].tx_id, tx2.tx_id); // LRU first
        assert_eq!(boosted[1].tx_id, tx1.tx_id);
        assert_eq!(db.total_boosted_bytes().expect("total"), 3000);

        db.deactivate_boost(&src2).expect("deactivate");
        assert_eq!(db.total_boosted_bytes().expect("total after"), 1000);
    }

    #[test]
    fn recovery_rolls_back_init_and_copying_and_deletes_tmp_copy() {
        let temp = TempDirGuard::new("recover_copying");
        let db = JournalDb::open(temp.path.join("journal.db")).expect("open db");

        let src = temp.path.join("hdd/pak0.pak");
        let dst = temp.path.join("ssd/pak0.pak");
        let tmp = tmp_copy_path(&dst);
        write_text(&src, b"original-hdd-data");
        write_text(&tmp, b"partial-ssd-copy");

        let tx = db
            .begin_transaction(&src, &dst, JournalOperation::Boost, 17)
            .expect("begin");
        db.update_state(&tx.tx_id, JournalState::Copying, None)
            .expect("update copying");

        let report = db.recover_incomplete_transactions().expect("recover");
        assert_eq!(report.total_incomplete, 1);
        assert_eq!(report.rolled_back, 1);
        assert_eq!(report.completed, 0);
        assert!(report.errors.is_empty());

        assert!(!tmp.exists());
        assert!(src.exists());
        let saved = db.get_entry(&tx.tx_id).expect("get").expect("exists");
        assert_eq!(saved.state, JournalState::RolledBack);
    }

    #[test]
    fn recovery_restores_tier_bak_for_verified_and_backup_renamed() {
        let temp = TempDirGuard::new("recover_bak");
        let db = JournalDb::open(temp.path.join("journal.db")).expect("open db");

        let src = temp.path.join("hdd/pak1.pak");
        let dst = temp.path.join("ssd/pak1.pak");
        let bak = backup_path(&src);
        write_text(&bak, b"original-hdd-backup");
        write_text(&dst, b"copied-ssd-data");

        let tx = db
            .begin_transaction(&src, &dst, JournalOperation::Boost, 19)
            .expect("begin");
        db.update_state(&tx.tx_id, JournalState::BackupRenamed, Some("abc"))
            .expect("update backup_renamed");

        let report = db.recover_incomplete_transactions().expect("recover");
        assert_eq!(report.rolled_back, 1);
        assert!(src.exists());
        assert!(!bak.exists());
        assert!(!dst.exists());
        assert_eq!(fs::read(&src).expect("read"), b"original-hdd-backup");
    }

    #[test]
    fn recovery_rolls_back_broken_symlink_created() {
        let temp = TempDirGuard::new("recover_broken_sym");
        let db = JournalDb::open(temp.path.join("journal.db")).expect("open db");

        let src = temp.path.join("hdd/pak2.pak");
        let dst = temp.path.join("ssd/pak2.pak");
        let bak = backup_path(&src);
        write_text(&bak, b"hdd-backup-intact");
        // Missing target & no valid symlink at `src`
        let tx = db
            .begin_transaction(&src, &dst, JournalOperation::Boost, 17)
            .expect("begin");
        db.update_state(&tx.tx_id, JournalState::SymlinkCreated, Some("abc"))
            .expect("update symlink_created");

        let report = db.recover_incomplete_transactions().expect("recover");
        assert_eq!(report.rolled_back, 1);
        assert!(src.exists());
        assert!(!bak.exists());
        assert_eq!(fs::read(&src).expect("read"), b"hdd-backup-intact");
    }

    #[test]
    fn validate_active_entries_detects_patched_and_broken_symlinks() {
        let temp = TempDirGuard::new("validate_entries");
        let db = JournalDb::open(temp.path.join("journal.db")).expect("open db");

        // Case 1: Source was overwritten by a regular file (game patch) -> stale target deleted
        let src_patched = temp.path.join("hdd/patched.pak");
        let dst_patched = temp.path.join("ssd/patched.pak");
        write_text(&src_patched, b"new-patched-file-from-steam");
        write_text(&dst_patched, b"old-cached-data");
        let tx1 = db
            .begin_transaction(&src_patched, &dst_patched, JournalOperation::Boost, 15)
            .expect("begin tx1");
        db.update_state(&tx1.tx_id, JournalState::Completed, Some("h1"))
            .expect("complete tx1");

        // Case 2: Source missing & target missing -> BrokenSymlink
        let src_broken = temp.path.join("hdd/missing.pak");
        let dst_broken = temp.path.join("ssd/missing.pak");
        let tx2 = db
            .begin_transaction(&src_broken, &dst_broken, JournalOperation::Boost, 100)
            .expect("begin tx2");
        db.update_state(&tx2.tx_id, JournalState::Completed, Some("h2"))
            .expect("complete tx2");

        let report = db.validate_active_entries().expect("validate");
        assert_eq!(report.checked_count, 2);
        assert_eq!(report.patched_count, 1);
        assert_eq!(report.broken_count, 1);
        assert_eq!(report.cleaned_bytes, b"old-cached-data".len() as u64);
        assert!(!dst_patched.exists());
        assert_eq!(db.list_active_boosted().expect("active").len(), 1);
    }

    #[test]
    fn recovery_preserves_ssd_target_when_backup_missing_in_symlink_created() {
        let temp = TempDirGuard::new("preserve_ssd");
        let db = JournalDb::open(temp.path.join("journal.db")).expect("open db");

        let src = temp.path.join("hdd/sole.pak");
        let dst = temp.path.join("ssd/sole.pak");
        write_text(&dst, b"sole-surviving-copy-on-ssd");

        let tx = db
            .begin_transaction(&src, &dst, JournalOperation::Boost, 26)
            .expect("begin");
        db.update_state(&tx.tx_id, JournalState::SymlinkCreated, Some("abc"))
            .expect("update symlink_created");

        let report = db.recover_incomplete_transactions().expect("recover");
        assert_eq!(report.rolled_back, 0);
        assert_eq!(report.errors.len(), 1);
        assert!(dst.exists());
        assert_eq!(fs::read(&dst).expect("read"), b"sole-surviving-copy-on-ssd");
    }

    #[test]
    fn recovery_completes_interrupted_restore_from_restore_tmp() {
        let temp = TempDirGuard::new("recover_restore");
        let db = JournalDb::open(temp.path.join("journal.db")).expect("open db");

        let src = temp.path.join("hdd/restored.pak");
        let dst = temp.path.join("ssd/restored.pak");
        let restore_tmp = restore_tmp_path(&src);
        write_text(&restore_tmp, b"verified-restored-bytes");
        write_text(&dst, b"verified-restored-bytes");

        let tx = db
            .begin_transaction(&src, &dst, JournalOperation::Restore, 23)
            .expect("begin");
        db.update_state(&tx.tx_id, JournalState::Verified, Some("abc"))
            .expect("update verified");

        let report = db.recover_incomplete_transactions().expect("recover");
        assert_eq!(report.completed, 1);
        assert!(src.exists());
        assert!(!restore_tmp.exists());
        assert!(!dst.exists());
        assert_eq!(fs::read(&src).expect("read"), b"verified-restored-bytes");
    }
}
