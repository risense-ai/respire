use anyhow::{ensure, Result};
use rusqlite::Connection;

pub(super) const CURRENT: i64 = 1;
pub(super) const PLAINTEXT_V2: i64 = 2;
pub const PLAINTEXT: i64 = 3;

pub(super) fn initialized_plaintext(connection: &Connection) -> Result<bool> {
    let version = require_supported(connection)?;
    ensure!(version != PLAINTEXT_V2,
        "plaintext v2 library requires verified clear-state conversion; original database unchanged");
    Ok(version == PLAINTEXT)
}

pub(super) fn require_legacy_writer(connection: &Connection) -> Result<()> {
    ensure!(require_supported(connection)? <= CURRENT,
        "plaintext library requires its explicit local writer; product sync is not enabled");
    Ok(())
}

pub(super) fn require_supported(connection: &Connection) -> Result<i64> {
    let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    ensure!(
        (0..=PLAINTEXT).contains(&version),
        "Unsupported local memory database version {version}; this Runtime supports through version {PLAINTEXT}. Use a compatible Runtime or restore a verified backup."
    );
    Ok(version)
}
#[cfg(test)]
mod tests {
    use super::super::LocalStore;
    use anyhow::Result;
    use rusqlite::Connection;

    #[test]
    fn refuses_an_unknown_version_before_any_local_database_mutation() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let database = directory.path().join("rsrs.db");
        let connection = Connection::open(&database)?;
        connection.execute_batch(
            "CREATE TABLE witness(value TEXT NOT NULL);
             INSERT INTO witness VALUES ('synthetic future database');
             PRAGMA user_version = 999001;",
        )?;
        drop(connection);
        let before = std::fs::read(&database)?;
        for open in [
            LocalStore::open,
            LocalStore::open_existing,
            LocalStore::open_read_only,
        ] {
            let error = match open(&database) {
                Ok(_) => anyhow::bail!("unsupported database version accepted"),
                Err(error) => error,
            };
            assert!(error.to_string().contains("database version 999001"));
            assert_eq!(std::fs::read(&database)?, before);
            assert!(!directory.path().join("rsrs.db-wal").exists());
        }
        Ok(())
    }
}
