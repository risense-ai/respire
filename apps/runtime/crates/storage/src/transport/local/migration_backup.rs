use anyhow::{ensure, Result};
use rusqlite::{
    backup::{Backup, StepResult},
    Connection,
};

#[path = "backup_restore.rs"]
mod preview_restore;

/// Outcome of committing a verified backup archive onto a live store.
pub struct RestoreOutcome {
    pub post_commit_warning: Option<String>,
}

fn copy_pages_atomic(source: &Connection, destination: &mut Connection) -> Result<()> {
    let backup = Backup::new(source, destination)?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(90);
    loop {
        ensure!(
            std::time::Instant::now() < deadline,
            "migration backup exceeded its deadline"
        );
        match backup.step(256)? {
            StepResult::Done => return Ok(()),
            StepResult::More => continue,
            StepResult::Busy | StepResult::Locked => {
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            _ => anyhow::bail!("unexpected migration backup step"),
        }
    }
}

/// An online backup made while a different source connection holds
/// BEGIN IMMEDIATE. Pending SQLite WAL data is included; do not file-copy.
pub(super) fn copy_and_check(source: &Connection, destination: &mut Connection) -> Result<()> {
    copy_pages_atomic(source, destination)?;
    let integrity: String = destination.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
    ensure!(
        integrity == "ok",
        "migration backup failed SQLite quick_check"
    );
    Ok(())
}

impl super::LocalStore {
    /// Keep Preview databases out of the legacy profile and page installers.
    pub fn require_legacy_generation(db: &Connection) -> Result<i64> {
        let version = super::schema_version::require_supported(db)?;
        let mut structured = db.prepare(
            "SELECT 1 FROM pragma_table_info('sync_outbox') WHERE name='local_payload'
             UNION ALL SELECT 1 FROM pragma_table_info('memories') WHERE name='payload_updated_at'",
        )?;
        ensure!(!structured.exists([])?, "structured database requires detached recovery");
        Ok(version)
    }

    /// Resolve the canonical SQLite database path open on the selected owner dispatcher.
    pub fn backup_target(&self) -> Result<std::path::PathBuf> {
        use anyhow::Context;
        let path = std::path::Path::new(self.connection.path().context("backup requires an on-disk store")?);
        let canonical = path.canonicalize()?;
        #[cfg(windows)]
        let same = canonical == path
            || canonical.to_str().and_then(|value| value.strip_prefix(r"\\?\")) == path.to_str();
        #[cfg(not(windows))]
        let same = canonical == path;
        ensure!(same, "backup target is not canonical");
        Ok(canonical)
    }

    /// Atomically replace this store's pages from a verified, private offline
    /// backup stage. Pre-commit failures return Err with live pages intact;
    /// post-commit hygiene failures surface a warning without failing the restore.
    pub fn restore_from_verified_stage(&self, staged: &std::path::Path) -> Result<RestoreOutcome> {
        Self::require_legacy_generation(&self.connection)?;
        self.restore_from_verified_stage_with(staged, |_| Ok(()), || Ok(()))
    }

    /// Consume the quiesced conversion connection. The journal must authenticate
    /// both generations, including the exact backup read transaction we copy.
    pub fn rollback_preview_stage(
        self,
        staged: &std::path::Path,
        verify: impl FnOnce(&Connection, &Connection) -> Result<()>,
    ) -> Result<RestoreOutcome> {
        ensure!(super::startup_schema::preview_current(&self.connection)?, "expected Preview generation");
        self.restore_from_verified_stage_with(staged, |source| verify(&self.connection, source), || Ok(()))
    }

    fn restore_from_verified_stage_with(
        &self,
        staged: &std::path::Path,
        verify_source: impl FnOnce(&Connection) -> Result<()>,
        post_check: impl FnOnce() -> Result<()>,
    ) -> Result<RestoreOutcome> {
        use rusqlite::OpenFlags;
        let flags = OpenFlags::SQLITE_OPEN_NOFOLLOW;
        let source = Connection::open_with_flags(staged, OpenFlags::SQLITE_OPEN_READ_ONLY | flags)?;
        source.execute_batch("BEGIN")?;
        Self::require_legacy_generation(&source)?;
        verify_source(&source)?;
        self.install_database(&source, post_check)
    }

    fn install_database(
        &self,
        source: &Connection,
        post_check: impl FnOnce() -> Result<()>,
    ) -> Result<RestoreOutcome> {
        use rusqlite::OpenFlags;
        // SQLite rolls back any failed copy before StepResult::Done.
        let live = self.backup_target()?;
        let mode: String = self.connection.query_row("PRAGMA journal_mode", [], |row| row.get(0))?;
        let flags = OpenFlags::SQLITE_OPEN_NOFOLLOW;
        let source_check: String = source.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
        ensure!(source_check == "ok", "staged backup failed SQLite quick_check");
        self.connection.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        let mut destination =
            Connection::open_with_flags(&live, OpenFlags::SQLITE_OPEN_READ_WRITE | flags)?;
        destination.busy_timeout(std::time::Duration::from_secs(5))?;
        copy_pages_atomic(source, &mut destination)?;
        crate::transport::local::invalidate_status_snapshot();

        // Phase 2 (post-commit): database pages are already committed on disk; never fail the op.
        let post_commit = (|| -> Result<()> {
            if mode.eq_ignore_ascii_case("wal") {
                let after: String =
                    destination.query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))?;
                ensure!(after.eq_ignore_ascii_case("wal"), "restored store failed to re-enable WAL");
            }
            destination.close().map_err(|(_, error)| error)?;
            self.connection.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
            let check: String = self
                .connection
                .query_row("PRAGMA quick_check", [], |row| row.get(0))?;
            ensure!(check == "ok", "restored live library failed SQLite quick_check");
            post_check()?;
            Ok(())
        })();
        Ok(RestoreOutcome {
            post_commit_warning: post_commit.err().map(|error| format!("{error:#}")),
        })
    }
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub(super) fn publish_before_ddl(
    database: &std::path::Path,
    next_version: i64,
    name_suffix: &str,
) -> Result<std::path::PathBuf> {
    publish_checked(database, next_version, name_suffix, |_| Ok(()))
}

/// Preview conversion owns the migration lease and keeps this transaction through DDL.
/// Supply the admitted generation's ordered manifest (including schema and version)
/// and the remaining backup budget after reserving conversion and journal space.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub(super) fn publish_verified_before_ddl<M: PartialEq>(
    writer: &rusqlite::Transaction<'_>,
    next_version: i64,
    name_suffix: &str,
    backup_budget: u64,
    expected: &M,
    read_manifest: impl Fn(&Connection) -> Result<M>,
) -> Result<std::path::PathBuf> {
    use rusqlite::{DatabaseName, OpenFlags, TransactionState};
    ensure!(
        writer.transaction_state(Some(DatabaseName::Main))? == TransactionState::Write,
        "migration backup requires main writer exclusion"
    );
    let path = writer
        .path()
        .filter(|path| !path.is_empty())
        .ok_or_else(|| anyhow::anyhow!("migration requires an on-disk database"))?;
    let pages: u64 = writer.query_row("PRAGMA main.page_count", [], |row| row.get(0))?;
    let size: u64 = writer.query_row("PRAGMA main.page_size", [], |row| row.get(0))?;
    ensure!(
        pages
            .checked_mul(size)
            .is_some_and(|bytes| bytes <= backup_budget),
        "insufficient space for migration backup"
    );
    ensure!(
        &read_manifest(writer)? == expected,
        "migration source generation changed"
    );
    publish_checked(path.as_ref(), next_version, name_suffix, |pending| {
        let snapshot = Connection::open_with_flags(
            pending,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        let check: String = snapshot.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
        ensure!(check == "ok", "reopened migration backup failed quick_check");
        ensure!(
            &read_manifest(&snapshot)? == expected,
            "migration backup manifest mismatch"
        );
        snapshot.close().map_err(|(_, error)| error)?;
        Ok(())
    })
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn publish_checked(
    database: &std::path::Path,
    next_version: i64,
    name_suffix: &str,
    verify: impl FnOnce(&std::path::Path) -> Result<()>,
) -> Result<std::path::PathBuf> {
    use respire_spawn::owner_credential::MigrationCopy;
    use rusqlite::OpenFlags;
    ensure!(next_version > 0, "invalid target schema version");
    let meta = std::fs::symlink_metadata(database)?;
    ensure!(
        meta.is_file() && !meta.file_type().is_symlink(),
        "unsafe SQLite backup source"
    );
    let parent = database
        .parent()
        .ok_or_else(|| anyhow::anyhow!("missing database parent"))?
        .canonicalize()?;
    let leaf = database
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| anyhow::anyhow!("expected portable database filename"))?;
    let filename = format!("{leaf}.bak-pre-v{next_version}-{name_suffix}");
    let pending = format!(".{filename}.pending");
    let stage = MigrationCopy::create(&parent, &pending)?;
    let source_identity = stage.source_identity(leaf)?;
    // Online Backup reads committed pages through WAL. Check the SQLite
    // companion names through the same native dirfd/handle, never through links.
    for extension in ["-wal", "-shm", "-journal"] {
        match stage.source_identity(&format!("{leaf}{extension}")) {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    let output = parent.join(&filename);
    let flags = OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let source =
        Connection::open_with_flags(parent.join(leaf), OpenFlags::SQLITE_OPEN_READ_ONLY | flags)?;
    {
        let mut copy =
            Connection::open_with_flags(stage.path(), OpenFlags::SQLITE_OPEN_READ_WRITE | flags)?;
        copy.busy_timeout(std::time::Duration::from_secs(3))?;
        // Do not create a sibling SQLite journal outside the private file's ACL.
        let staging_mode: String =
            copy.query_row("PRAGMA journal_mode=MEMORY", [], |r| r.get(0))?;
        ensure!(
            staging_mode.eq_ignore_ascii_case("memory"),
            "private backup staged with disk journal"
        );
        copy_and_check(&source, &mut copy)?;
        // Online Backup writes a standalone SQLite database. A WAL destination
        // would make this single-file publish incomplete on crash.
        let mode: String = copy.query_row("PRAGMA journal_mode=DELETE", [], |r| r.get(0))?;
        ensure!(
            mode.eq_ignore_ascii_case("delete"),
            "backup is not standalone"
        );
        copy.close().map_err(|(_, error)| error)?;
    }
    verify(stage.path())?;
    ensure!(
        stage.source_identity(leaf)? == source_identity,
        "migration source changed during backup"
    );
    drop(source);
    stage.publish(&filename)?;
    Ok(output)
}
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
#[cfg(test)]
fn guarded_schema_edit(
    live: &mut Connection,
    database: &std::path::Path,
    suffix: &str,
    edit: impl FnOnce(&Connection) -> Result<()>,
) -> Result<std::path::PathBuf> {
    let tx = live.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    super::schema_version::require_supported(&tx)?;
    let backup = publish_before_ddl(database, 1, suffix)?;
    super::witness::register_witness_functions(&tx)?;
    super::schema::apply_schema_steps(&tx)?;
    edit(&tx)?;
    let check: String = tx.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
    ensure!(check == "ok", "migrated database failed SQLite quick_check");
    tx.commit()?;
    Ok(backup)
}
#[cfg(all(test, any(windows, target_os = "linux", target_os = "macos")))]
mod verified_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::{OpenFlags, TransactionBehavior};

    #[test]
    fn migration_backup_keeps_writer_fence_against_a_separate_process() -> Result<()> {
        const CHILD: &str = "RESPIRE_GOLDEN_LOCK_CHILD_DB";
        if let Some(path) = std::env::var_os(CHILD) {
            let mut writer = Connection::open(path)?;
            writer.busy_timeout(std::time::Duration::ZERO)?;
            let outcome = writer.transaction_with_behavior(TransactionBehavior::Immediate);
            assert!(matches!(outcome,
                Err(rusqlite::Error::SqliteFailure(ref error, _))
                if error.code == rusqlite::ErrorCode::DatabaseBusy));
            return Ok(());
        }
        let temporary = tempfile::tempdir()?;
        #[cfg(windows)]
        let root = respire_spawn::owner_credential::LocalSpaceNamespace::make_fixture_installation(
            temporary.path(),
        )?;
        #[cfg(not(windows))]
        let root = temporary.path().canonicalize()?;
        let path = root.join("source.db");
        let mut source = Connection::open(&path)?;
        source.execute_batch(
            "PRAGMA journal_mode=WAL;
            CREATE TABLE data(value TEXT);
            INSERT INTO data VALUES ('committed synthetic witness');",
        )?;
        let fence = source.transaction_with_behavior(TransactionBehavior::Immediate)?;
        publish_before_ddl(&path, 1, "native-fence")?;
        let child = std::process::Command::new(std::env::current_exe()?)
            .args(["--exact",
                "transport::local::migration_backup::tests::migration_backup_keeps_writer_fence_against_a_separate_process",
                "--nocapture"])
            .env(CHILD, &path)
            .output()?;
        assert!(
            child.status.success(),
            "competing process did not fail closed: {} {}",
            String::from_utf8_lossy(&child.stdout),
            String::from_utf8_lossy(&child.stderr)
        );
        assert!(String::from_utf8_lossy(&child.stdout).contains("1 passed"));
        fence.rollback()?;
        Ok(())
    }
    #[test]
    fn online_backup_keeps_wal_grants_and_pending_outbox_before_any_ddl() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("original.db");
        let mut original = Connection::open(&path)?;
        original.execute_batch(
            "
            PRAGMA journal_mode=WAL;
            PRAGMA wal_autocheckpoint=0;
            CREATE TABLE memories(id TEXT PRIMARY KEY,ciphertext TEXT);
            CREATE TABLE grants(id TEXT PRIMARY KEY,token_hash TEXT);
            CREATE TABLE sync_outbox(id TEXT PRIMARY KEY,payload TEXT,status TEXT);
            INSERT INTO memories VALUES ('fixture','synthetic historical ciphertext');
            INSERT INTO grants VALUES ('fixture','synthetic private token hash');
            INSERT INTO sync_outbox VALUES ('fixture','synthetic durable operation','pending');
        ",
        )?;
        let fence = original.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let other_writer = Connection::open(&path)?;
        other_writer.busy_timeout(std::time::Duration::ZERO)?;
        assert!(other_writer.execute("DELETE FROM grants", []).is_err());
        let source = Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        let dest = directory.path().join("backup.db");
        let mut destination = Connection::open(&dest)?;
        copy_and_check(&source, &mut destination)?;
        let text = |sql| destination.query_row::<String, _, _>(sql, [], |r| r.get(0));
        assert_eq!(
            text("SELECT ciphertext FROM memories")?,
            "synthetic historical ciphertext"
        );
        assert_eq!(
            text("SELECT token_hash FROM grants")?,
            "synthetic private token hash"
        );
        assert_eq!(text("SELECT status FROM sync_outbox")?, "pending");
        assert_eq!(
            text("SELECT payload FROM sync_outbox")?,
            "synthetic durable operation"
        );
        assert_eq!(
            destination.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?,
            0
        );
        fence.execute("CREATE INDEX example ON memories(ciphertext)", [])?;
        fence.rollback()?;
        assert!(!original
            .prepare("SELECT 1 FROM sqlite_schema WHERE name='example'")?
            .exists([])?);
        assert!(!destination
            .prepare("SELECT 1 FROM sqlite_schema WHERE name='example'")?
            .exists([])?);
        Ok(())
    }
    #[test]
    fn owner_only_publication_precedes_schema_changes_and_collision_aborts() -> Result<()> {
        let dir = tempfile::tempdir()?;
        #[cfg(windows)]
        let profile =
            respire_spawn::owner_credential::LocalSpaceNamespace::make_fixture_installation(
                dir.path(),
            )?;
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let profile = dir.path().canonicalize()?;
        let path = profile.join("original.db");
        let mut original = Connection::open(&path)?;
        original.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;
            CREATE TABLE access_grants(id TEXT, token_hash TEXT);
            CREATE TABLE sync_outbox(id TEXT, state TEXT);
            INSERT INTO access_grants VALUES ('g','synthetic private hash');
            INSERT INTO sync_outbox VALUES ('o','pending');",
        )?;
        let fence = original.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let backup = publish_before_ddl(&path, 1, "synthetic-unique")?;
        assert_eq!(
            backup.file_name().unwrap(),
            "original.db.bak-pre-v1-synthetic-unique"
        );
        fence.execute("CREATE INDEX only_new ON access_grants(id)", [])?;
        fence.commit()?;
        let snapshot = Connection::open_with_flags(&backup, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        assert_eq!(
            snapshot.query_row::<String, _, _>(
                "SELECT token_hash FROM access_grants",
                [],
                |row| row.get(0)
            )?,
            "synthetic private hash"
        );
        assert_eq!(
            snapshot
                .query_row::<String, _, _>("SELECT state FROM sync_outbox", [], |row| row.get(0))?,
            "pending"
        );
        assert!(!snapshot
            .prepare("SELECT 1 FROM sqlite_schema WHERE name='only_new'")?
            .exists([])?);
        drop(snapshot);
        let original_backup = std::fs::read(&backup)?;
        let fence = original.transaction_with_behavior(TransactionBehavior::Immediate)?;
        assert!(publish_before_ddl(&path, 1, "synthetic-unique").is_err());
        fence.rollback()?;
        assert_eq!(std::fs::read(&backup)?, original_backup);
        let alias = profile.join("same-inode-alias.db");
        std::fs::hard_link(&path, &alias)?;
        assert!(publish_before_ddl(&path, 1, "blocked-hardlink").is_err());
        assert!(!profile
            .join("original.db.bak-pre-v1-blocked-hardlink")
            .exists());
        std::fs::remove_file(alias)?;
        assert!(!profile
            .join(".original.db.bak-pre-v1-synthetic-unique.pending")
            .exists());
        assert!(original
            .prepare("SELECT 1 FROM sqlite_schema WHERE name='only_new'")?
            .exists([])?);
        Ok(())
    }
    #[test]
    #[ignore = "requires the exact published Golden file passed by the native operator"]
    fn published_golden_repair_is_durable_and_failure_keeps_original() -> Result<()> {
        use sha2::{Digest, Sha256};
        let golden = std::path::PathBuf::from(
            std::env::var_os("RESPIRE_TEST_GOLDEN_DB")
                .ok_or_else(|| anyhow::anyhow!("provide the published Golden DB explicitly"))?,
        );
        let bytes = std::fs::read(golden)?;
        assert_eq!(
            hex::encode(Sha256::digest(&bytes)),
            "a081b149521d3dd516fdda50bc744249293fb30990e3b98d1ee392189fe02c9d"
        );
        let dir = tempfile::tempdir()?;
        #[cfg(windows)]
        let root = respire_spawn::owner_credential::LocalSpaceNamespace::make_fixture_installation(
            dir.path(),
        )?;
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let root = dir.path().canonicalize()?;
        let path = root.join("rsrs.db");
        std::fs::write(&path, bytes)?;
        let mut current = Connection::open(&path)?;
        current.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;
            DROP INDEX idx_memories_updated;
            INSERT INTO access_grants(id,label,root_id,token_hash,created_at)
            VALUES('synthetic','known','root','synthetic-token-hash','2026-01-01');
            INSERT INTO sync_outbox(op_id,id,user,ciphertext,nonce,updated_at,deleted)
            VALUES('synthetic','root','synthetic-user','synthetic-ciphertext','synthetic-nonce','2026-01-01',0);")?;
        let has_index = |db: &Connection| -> Result<bool> {
            Ok(db
                .prepare("SELECT 1 FROM sqlite_schema WHERE name='idx_memories_updated'")?
                .exists([])?)
        };
        assert!(!has_index(&current)?);
        let blocked = root.join("rsrs.db.bak-pre-v1-collision");
        std::fs::write(&blocked, b"unchanged collision sentinel")?;
        assert!(
            guarded_schema_edit(&mut current, &path, "collision", |_| panic!("no admission"))
                .is_err()
        );
        assert!(!has_index(&current)?);
        assert_eq!(std::fs::read(blocked)?, b"unchanged collision sentinel");
        assert!(
            guarded_schema_edit(&mut current, &path, "injected-fail", |_| anyhow::bail!(
                "post-DDL rollback"
            ))
            .is_err()
        );
        assert!(!has_index(&current)?);
        assert!(root.join("rsrs.db.bak-pre-v1-injected-fail").is_file());
        let backup = guarded_schema_edit(&mut current, &path, "verified", |tx| {
            assert!(has_index(tx)?);
            let original = Connection::open_with_flags(
                root.join("rsrs.db.bak-pre-v1-verified"),
                OpenFlags::SQLITE_OPEN_READ_ONLY,
            )?;
            assert!(!has_index(&original)?);
            assert_eq!(
                original.query_row::<String, _, _>(
                    "SELECT token_hash FROM access_grants",
                    [],
                    |r| r.get(0)
                )?,
                "synthetic-token-hash"
            );
            assert_eq!(
                original
                    .query_row::<String, _, _>("SELECT state FROM sync_outbox", [], |r| r.get(0))?,
                "pending"
            );
            Ok(())
        })?;
        assert!(backup.is_file());
        drop(current);
        let reopened = super::super::LocalStore::open(&path)?;
        drop(reopened);
        let current = Connection::open(&path)?;
        assert!(has_index(&current)?);
        assert_eq!(
            current.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?,
            0
        );
        assert_eq!(
            current.query_row::<String, _, _>("SELECT token_hash FROM access_grants", [], |r| r
                .get(0))?,
            "synthetic-token-hash"
        );
        assert_eq!(
            current.query_row::<String, _, _>("SELECT state FROM sync_outbox", [], |r| r.get(0))?,
            "pending"
        );
        Ok(())
    }

    #[test]
    fn restore_separates_pre_commit_failures_from_post_commit_checks() -> Result<()> {
        let dir = tempfile::tempdir()?;
        #[cfg(windows)]
        let root = respire_spawn::owner_credential::LocalSpaceNamespace::make_fixture_installation(
            &dir.path().canonicalize()?,
        )?;
        #[cfg(not(windows))]
        let root = dir.path().canonicalize()?;
        let live_path = root.join("live.db");
        let staged_path = root.join("staged.db");
        {
            let conn = Connection::open(&live_path)?;
            conn.execute_batch("CREATE TABLE items(val TEXT); INSERT INTO items VALUES('before');")?;
        }
        {
            let staged = Connection::open(&staged_path)?;
            staged.execute_batch("CREATE TABLE items(val TEXT); INSERT INTO items VALUES('after');")?;
        }
        let store = super::super::LocalStore::open(&live_path)?;
        let bad_stage = root.join("corrupt.db");
        std::fs::write(&bad_stage, b"not-a-sqlite-db")?;
        assert!(store.restore_from_verified_stage(&bad_stage).is_err());
        let intact: String = Connection::open(&live_path)?.query_row("SELECT val FROM items", [], |r| r.get(0))?;
        assert_eq!(intact, "before");

        let outcome = store.restore_from_verified_stage_with(&staged_path, |_| Ok(()), || {
            anyhow::bail!("simulated post-commit hygiene warning")
        })?;
        assert!(outcome.post_commit_warning.is_some());
        let restored: String = Connection::open(&live_path)?.query_row("SELECT val FROM items", [], |r| r.get(0))?;
        assert_eq!(restored, "after");
        Ok(())
    }
}
