//! Explicit Preview startup boundary. Only this entry may convert legacy data.
use super::{
    admission::{self, References, Route},
    preview::{check_foreign_keys, install, references},
    schema_version::PREVIEW,
    witness, LocalStore,
};
use crate::{
    transport::local::{
        migration_backup,
        migration_manifest::{self, parity},
        record_conversion,
        sync::pending_conversion::{self, Binding},
    },
    SessionKeys,
};
use anyhow::{ensure, Result};
use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};
use std::path::{Path, PathBuf};

#[cfg(test)]
pub(super) mod rehearsal;
#[cfg(test)]
mod tests;
mod recovery;

/// Prepared by App under the scope lease. The backup budget excludes the
/// journal and conversion reserve. Only proven pre-capture IDs may be added.
pub struct PreviewUpgrade<'a> {
    pub keys: &'a SessionKeys,
    pub backup_budget: u64,
    pub binding: Binding<'a>,
    pub uncaptured: &'a [&'a str],
}

impl LocalStore {
    /// Caller holds the verified scope lease and has quiesced all workers.
    /// The preparation reader is a staged snapshot. Use the caller's verified
    /// scope for identity and resolve factors only for a legacy generation.
    /// Supply migration::convert_v1_memory_receipts for the App-owned projection.
    /// None means already current. Reclassify on an uncertain commit before retry.
    pub fn upgrade_preview<'a>(
        path: &Path,
        prepare: impl FnOnce(&Connection) -> Result<PreviewUpgrade<'a>>,
        convert_receipts: impl FnOnce(&Transaction<'_>, &SessionKeys) -> Result<()>,
    ) -> Result<Option<PathBuf>> {
        let known = references()?;
        let inspection = admission::inspect_existing(path, known)?;
        let route = inspection.route;
        let read = &inspection.db;
        if route == Route::Current {
            check_foreign_keys(read)?;
            return Ok(None);
        }
        let manifest = if route == Route::UpgradeHistorical {
            migration_manifest::read_historical
        } else {
            migration_manifest::read
        };
        let expected = manifest(read)?;
        let PreviewUpgrade {
            keys,
            backup_budget,
            binding,
            uncaptured,
        } = prepare(read)?;
        drop(inspection);
        let mut db = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        db.execute_batch("PRAGMA foreign_keys=ON")?;
        witness::register_witness_functions(&db)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        ensure!(
            admission::inspect(&tx, known)? == route,
            "migration route changed"
        );
        let suffix = format!(
            "{}-{}",
            chrono::Utc::now().format("%Y%m%dT%H%M%S"),
            uuid::Uuid::new_v4().simple()
        );
        let backup = migration_backup::publish_verified_before_ddl(
            &tx,
            PREVIEW,
            &suffix,
            backup_budget,
            &expected,
            manifest,
        )?;
        project(&tx, known, route, keys, binding, uncaptured, convert_receipts)?;
        #[cfg(test)]
        rehearsal::boundary("before-commit");
        tx.commit()?;
        #[cfg(test)]
        rehearsal::boundary("after-commit");
        Ok(Some(backup))
    }
}

fn project(
    tx: &Transaction<'_>,
    known: &References,
    route: Route,
    keys: &SessionKeys,
    binding: Binding<'_>,
    uncaptured: &[&str],
    convert_receipts: impl FnOnce(&Transaction<'_>, &SessionKeys) -> Result<()>,
) -> Result<()> {
    if route == Route::UpgradeHistorical {
        super::preview::complete_historical(tx)?;
    }
    // #392 inserts only independently proven missing operations. Include
    // their generated identities in the immutable comparison baseline.
    pending_conversion::backfill(tx, uncaptured)?;
    let before = parity::capture(tx, keys, matches!(binding, Binding::Device))?;
    #[cfg(test)]
    rehearsal::before_ddl(tx)?;
    record_conversion::convert(tx, keys)?;
    let queue = pending_conversion::convert(tx, keys, Some(binding), &[], |_, _| Ok(()))?;
    convert_receipts(tx, keys)?;
    install(tx)?;
    ensure!(
        tx.db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER)?
            && known.current.contains(&admission::definitions(tx)?),
        "unexpected converted schema or triggers"
    );
    ensure!(
        tx.pragma_query_value(None, "foreign_keys", |row| row.get::<_, bool>(0))?,
        "foreign key enforcement disabled"
    );
    admission::check_startup_rows(tx, known)?;
    check_foreign_keys(tx)?;
    let check: String = tx.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
    ensure!(check == "ok", "converted database failed quick_check");
    before.verify(tx, queue)?;
    ensure!(
        !tx.is_autocommit()
            && super::schema_version::require_supported(tx)?
                == if route == Route::UpgradeV1 { 1 } else { 0 },
        "migration transaction changed"
    );
    #[cfg(test)]
    rehearsal::boundary("version-write");
    tx.pragma_update(None, "user_version", PREVIEW)?;
    Ok(())
}
