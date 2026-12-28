//! Atomic SQLite page installation and post-commit warning boundary.
use super::*;
impl crate::transport::local::LocalStore {
    pub(super) fn install_database(
        &self,
        source: &Connection,
        post_check: impl FnOnce() -> Result<()>,
    ) -> Result<RestoreOutcome> {
        use rusqlite::OpenFlags;
        // SQLite rolls back any failed copy before StepResult::Done.
        let live = self.backup_target()?;
        let mode: String = self
            .connection
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))?;
        let flags = OpenFlags::SQLITE_OPEN_NOFOLLOW;
        let source_check: String = source.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
        ensure!(
            source_check == "ok",
            "staged backup failed SQLite quick_check"
        );
        self.connection
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        let mut destination =
            Connection::open_with_flags(&live, OpenFlags::SQLITE_OPEN_READ_WRITE | flags)?;
        destination.busy_timeout(std::time::Duration::from_secs(5))?;
        copy_pages_atomic(source, &mut destination, true)?;
        crate::transport::local::invalidate_status_snapshot();

        // Phase 2 (post-commit): database pages are already committed on disk; never fail the op.
        let post_commit = (|| -> Result<()> {
            preview_restore::boundary("after-commit")?;
            if mode.eq_ignore_ascii_case("wal") {
                let after: String =
                    destination.query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))?;
                ensure!(
                    after.eq_ignore_ascii_case("wal"),
                    "restored store failed to re-enable WAL"
                );
            }
            destination.close().map_err(|(_, error)| error)?;
            self.connection
                .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
            let check: String = self
                .connection
                .query_row("PRAGMA quick_check", [], |row| row.get(0))?;
            ensure!(
                check == "ok",
                "restored live library failed SQLite quick_check"
            );
            preview_restore::boundary("after-reopen")?;
            post_check()?;
            Ok(())
        })();
        Ok(RestoreOutcome {
            post_commit_warning: post_commit.err().map(|error| format!("{error:#}")),
        })
    }
}
