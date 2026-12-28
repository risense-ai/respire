//! Read-only admission for authenticated archives and private downgrade copies.
use super::*;

fn reader(path: &Path) -> Result<Connection> {
    Ok(Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?)
}

impl LocalStore {
    /// The authenticated archive carries exactly one extra challenge table.
    /// Compare its catalog before accepting it, without repairing either version.
    pub fn validate_preview_archive(path: &Path) -> Result<()> {
        let db = reader(path)?;
        let tx = db.unchecked_transaction()?;
        Self::validate_archive_connection(&tx)
    }

    pub(in crate::transport::local) fn validate_archive_connection(db: &Connection) -> Result<()> {
        let mut known = references()?.clone();
        let challenge = (
            "table".to_owned(),
            "snapshot_key_check".to_owned(),
            "CREATE TABLE snapshot_key_check(singleton INTEGER PRIMARY KEY CHECK(singleton=1),nonce TEXT NOT NULL,ciphertext TEXT NOT NULL)".to_owned(),
        );
        for catalog in known
            .legacy
            .iter_mut()
            .chain(&mut known.current)
        {
            catalog.push(challenge.clone());
            catalog.sort();
        }
        admission::inspect(db, &known)?;
        check_foreign_keys(db)?;
        migration_manifest::read(db)?;
        Ok(())
    }

    /// Compare an independently reconciled legacy image with the frozen private
    /// Preview generation. The caller retains both images and the scope lease.
    /// Only a disposable SQLite copy receives the forward projection. No missing
    /// delivery identity may be manufactured during downgrade verification.
    pub fn verify_preview_downgrade(
        current: &Path,
        legacy: &Path,
        keys: &SessionKeys,
        binding: Binding<'_>,
        convert_receipts: impl FnOnce(&Transaction<'_>, &SessionKeys) -> Result<()>,
    ) -> Result<()> {
        let known = references()?;
        let db = reader(current)?;
        let frozen = db.unchecked_transaction()?;
        ensure!(
            admission::inspect(&frozen, known)? == Route::Current,
            "Preview generation required"
        );
        check_foreign_keys(&frozen)?;
        let expected = migration_manifest::read(&frozen)?;
        frozen.commit()?;
        let source = reader(legacy)?;
        // SQLite owns this temporary database and deletes it on close.
        let mut scratch = Connection::open("")?;
        migration_backup::copy_and_check(&source, &mut scratch)?;
        scratch.execute_batch("PRAGMA foreign_keys=ON")?;
        witness::register_witness_functions(&scratch)?;
        let tx = scratch.transaction()?;
        let route = admission::inspect(&tx, known)?;
        ensure!(
            matches!(route, Route::UpgradeV1 | Route::UpgradeUnversioned),
            "legacy copy required"
        );
        project(&tx, known, route, keys, binding, &[], convert_receipts)?;
        ensure!(
            migration_manifest::read(&tx)? == expected,
            "incomplete downgrade reconciliation; preserve both generations and keep sync paused"
        );
        tx.rollback()?;
        Ok(())
    }
}
