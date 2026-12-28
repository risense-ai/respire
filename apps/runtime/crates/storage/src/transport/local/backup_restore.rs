//! Explicit same-generation Preview restore, after native owner confirmation.
use super::{copy_and_check, publish_checked, RestoreOutcome};
use crate::transport::local::{schema_version, startup_schema, store_scope, LocalStore};
use anyhow::{ensure, Context, Result};
use respire_spawn::owner_credential::MigrationCopy;
use rusqlite::{Connection, OpenFlags};
use std::path::Path;

fn identity(db: &Connection) -> Result<(String, String)> {
    Ok(db.query_row(
        "SELECT (SELECT value FROM meta WHERE key=?1),
                (SELECT value FROM meta WHERE key='witness_library_id_v1')",
        [store_scope::KEY],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?)
}

impl LocalStore {
    /// Restore only an authenticated portable archive of this exact owner,
    /// installation, space, generation and binding. Keep all displaced work in
    /// a private online backup; quarantine restored sync work until reconciled.
    pub fn restore_preview_from_verified_stage(
        &self,
        staged: &Path,
        owner: &str,
        snapshot: &str,
    ) -> Result<RestoreOutcome> {
        ensure!(
            startup_schema::preview_current(&self.connection)?,
            "expected Preview generation"
        );
        ensure!(self.local_owner()? == owner, "backup restore owner changed");
        let expected = identity(&self.connection)?;
        let source = Connection::open_with_flags(
            staged,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        source.execute_batch("BEGIN")?;
        Self::validate_archive_connection(&source)?;
        let version: i64 = source.pragma_query_value(None, "user_version", |row| row.get(0))?;
        ensure!(
            version == schema_version::PREVIEW,
            "expected Preview archive"
        );
        ensure!(
            identity(&source)? == expected,
            "backup restore generation or binding changed"
        );
        ensure!(
            !source.prepare("SELECT 1 FROM access_grants")?.exists([])?,
            "portable archive contains grants"
        );
        let live = self.backup_target()?;
        let parent = live.parent().context("missing restore parent")?;
        let suffix = format!("http-restore-{}", uuid::Uuid::new_v4().simple());
        let prepared = MigrationCopy::create(parent, &format!(".{suffix}.pending"))?;
        let mut copy = Connection::open_with_flags(
            prepared.path(),
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        copy.execute_batch("PRAGMA journal_mode=MEMORY")?;
        copy_and_check(&source, &mut copy)?;
        // The sealed challenge authenticates the archive, not the live schema.
        copy.execute_batch("PRAGMA journal_mode=MEMORY; DROP TABLE snapshot_key_check")?;
        ensure!(
            startup_schema::preview_current(&copy)?,
            "invalid restored Preview schema"
        );
        ensure!(
            self.local_owner()? == owner && identity(&self.connection)? == expected,
            "restore owner generation changed during preparation"
        );
        let recovery = publish_checked(&live, schema_version::PREVIEW, &suffix, |path| {
            let backup = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            ensure!(
                identity(&backup)? == expected,
                "recovery generation changed"
            );
            Ok(())
        })?;
        copy.execute(
            "INSERT INTO meta(key,value) VALUES('snapshot_sync_quarantine_v1',?1)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            [serde_json::json!({"snapshot": snapshot, "before_restore": recovery.file_name().context("missing recovery name")?.to_string_lossy()}).to_string()],
        )?;
        ensure!(
            identity(&self.connection)? == expected,
            "restore generation changed before install"
        );
        self.install_database(&copy, || Ok(()))
    }
}

#[cfg(test)]
#[path = "backup_restore_tests.rs"]
mod tests;
