//! Explicit same-generation Preview restore, after native owner confirmation.
use super::{copy_and_check, RestoreOutcome};
use crate::transport::local::{schema_version, startup_schema, store_scope, LocalStore};
use anyhow::{ensure, Context, Result};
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
        custody_root: &Path,
        owner: &str,
        snapshot: &str,
    ) -> Result<RestoreOutcome> {
        ensure!(
            startup_schema::preview_current(&self.connection)?,
            "expected Preview generation"
        );
        ensure!(self.local_owner()? == owner, "backup restore owner changed");
        let expected = identity(&self.connection)?;
        let receipt: serde_json::Value = serde_json::from_str(&expected.0)?;
        let scope: crate::transport::local::StoreScope =
            serde_json::from_value(receipt["scope"].clone())?;
        ensure!(
            scope.profile == custody_root
                && scope.owner == owner
                && scope.database == self.backup_target()?,
            "restore custody selection changed"
        );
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

        let suffix = format!("http-restore-{}", uuid::Uuid::new_v4().simple());
        let prepared = crate::transport::local::backup_pending::create(custody_root)?;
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
        let recovery_stage = crate::transport::local::backup_pending::create(custody_root)?;
        let mut recovery_copy = Connection::open_with_flags(
            recovery_stage.path(),
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        recovery_copy.execute_batch("PRAGMA journal_mode=MEMORY")?;
        copy_and_check(&self.connection, &mut recovery_copy)?;
        ensure!(
            identity(&recovery_copy)? == expected,
            "recovery generation changed"
        );
        recovery_copy.execute_batch("PRAGMA journal_mode=DELETE")?;
        recovery_copy.close().map_err(|(_, error)| error)?;
        boundary("before-publication")?;
        let recovery_name = format!(
            "{}.bak-pre-v2-{suffix}",
            live.file_name()
                .context("missing database name")?
                .to_string_lossy()
        );
        #[cfg(test)]
        tests::interruptions::before_publish(&custody_root.join(&recovery_name))?;
        recovery_stage.publish(&recovery_name)?;
        let recovery = custody_root.join(recovery_name);
        boundary("after-publication")?;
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

#[cfg(test)]
pub(super) fn boundary(phase: &str) -> Result<()> {
    tests::boundary(phase)
}
#[cfg(not(test))]
#[inline]
pub(super) fn boundary(_phase: &str) -> Result<()> {
    Ok(())
}
