//! Preview catalogs come from trusted DDL, never from the library being opened.
use super::{
    admission::{self, References, Route},
    all_steps, schema, schema_version, witness, Connection, LocalStore, OpenFlags, Path, Result,
};
use anyhow::{ensure, Context};
use rusqlite::{Transaction, TransactionBehavior};
use std::sync::OnceLock;

pub(super) fn install(tx: &Transaction<'_>) -> Result<()> {
    LocalStore::install_structured_triggers(tx)?;
    #[cfg(test)]
    if tx.path().is_some_and(|path| !path.is_empty()) {
        super::upgrade::rehearsal::boundary("trigger-install");
    }
    tx.execute_batch(LocalStore::MEMORY_RECEIPT_INDEX_SQL)?;
    tx.execute_batch(LocalStore::RESIDENT_INDEX_SQL)?;
    Ok(())
}

pub(super) fn check_foreign_keys(db: &Connection) -> Result<()> {
    ensure!(
        !db.prepare("PRAGMA foreign_key_check")?.exists([])?,
        "migration foreign key violation"
    );
    Ok(())
}

// The shipped sync script ends with unconditional legacy dirty capture.
// Only #392 may create missing operations from verified pre-capture IDs.
pub(super) fn complete_historical(tx: &Transaction<'_>) -> Result<()> {
    let (ddl, _) = include_str!("../sync_schema.sql")
        .split_once("-- Upgrade capture must happen before the first network pull.")
        .context("missing legacy capture boundary")?;
    super::apply_steps(tx, ddl)
}

pub(super) fn initialize(tx: &Transaction<'_>) -> Result<()> {
    schema::add_structured_columns(tx)?;
    tx.execute_batch(include_str!("../sync/structured_capture.sql"))?;
    install(tx)
}

pub(super) fn references() -> Result<&'static References> {
    static KNOWN: OnceLock<References> = OnceLock::new();
    if let Some(known) = KNOWN.get() {
        return Ok(known);
    }
    let mut known = References::default();
    // App diary caches are optional, but only their complete shipped shape
    // may accompany a library. Pin both before and after structured DDL.
    const DIARY: &str = "CREATE TABLE diary_sources(id TEXT PRIMARY KEY, source TEXT NOT NULL);
        CREATE TABLE diary_artifacts(id TEXT PRIMARY KEY, source_id TEXT NOT NULL, generation TEXT NOT NULL, artifact BLOB NOT NULL);
        CREATE INDEX idx_diary_artifacts_source_id ON diary_artifacts(source_id)";
    for legacy in ["", include_str!("legacy_1x.sql")] {
        let mut db = Connection::open_in_memory()?;
        witness::register_witness_functions(&db)?;
        let tx = db.transaction()?;
        if !legacy.is_empty() {
            tx.execute_batch(legacy)?;
            known.historical = admission::definitions(&tx)?;
        }
        all_steps(&tx)?;
        if legacy.is_empty() {
            known.required_meta = tx
                .prepare("SELECT key FROM meta")?
                .query_map([], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
        }
        for cache in ["", DIARY] {
            tx.execute_batch(cache)?;
            known.legacy.push(admission::definitions(&tx)?);
            tx.execute_batch("SAVEPOINT candidate")?;
            initialize(&tx)?;
            known.current.push(admission::definitions(&tx)?);
            tx.execute_batch("ROLLBACK TO candidate; RELEASE candidate")?;
        }
    }
    let _ = KNOWN.set(known);
    KNOWN.get().context("Preview catalog unavailable")
}

// Ordinary connections validate DDL without scanning all stored pages or
// replaying the legacy sync maintenance. Conversion owns full integrity checks.
pub(in crate::transport::local) fn current(db: &Connection) -> Result<bool> {
    if schema_version::supported_through(db, schema_version::PREVIEW)? != schema_version::PREVIEW {
        return Ok(false);
    }
    ensure!(
        admission::classify_schema(db, references()?)? == Route::Current,
        "invalid Preview library"
    );
    Ok(true)
}

#[cfg(test)]
#[path = "preview_tests.rs"]
mod tests;

impl LocalStore {
    /// Inspect under the library lease before opening the source for writing.
    pub fn preview_ready(path: &Path) -> Result<bool> {
        let inspected = admission::inspect_existing(path, references()?)?;
        if inspected.route != Route::Current {
            return Ok(false);
        }
        check_foreign_keys(&inspected.db)?;
        Ok(true)
    }

    /// Preview startup for a verified existing scope. Legacy libraries require
    /// separate owner preparation and an explicit upgrade transaction.
    pub fn open_preview(path: &Path) -> Result<Self> {
        ensure!(Self::preview_ready(path)?, "legacy library requires explicit Preview upgrade");
        let store = Self::open_existing(path)?;
        store.require_preview_generation()?;
        store.connection.execute_batch("PRAGMA journal_mode=WAL")?;
        Ok(store)
    }

    /// Keep a verified local scope out of legacy-generation connections.
    pub fn require_preview_generation(&self) -> Result<()> {
        ensure!(
            schema_version::supported_through(&self.connection, schema_version::PREVIEW)?
                == schema_version::PREVIEW,
            "Preview generation changed"
        );
        Ok(())
    }

    /// The caller holds the scope lease and has verified that no prior library
    /// is expected. A collision requires new identity evidence from the owner.
    pub fn create_preview(path: &Path) -> Result<Self> {
        Self::create_preview_with_model(path, None)
    }

    pub fn create_preview_with_model(
        path: &Path,
        selection: Option<respire_core_sdk::profiles::Selection>,
    ) -> Result<Self> {
        let reservation = admission::reserve_unused(path)?;
        let store = Self::initialize_preview_file(path, selection)?;
        drop(reservation);
        Ok(store)
    }

    /// Initialize an exclusively created native file while the caller retains
    /// cleanup custody until the library receipt is published.
    pub fn create_preview_reserved(
        reservation: &respire_spawn::owner_credential::MigrationCopy,
        selection: Option<respire_core_sdk::profiles::Selection>,
    ) -> Result<Self> {
        let path = reservation.path();
        let parent = respire_spawn::owner_credential::MigrationSource::open(
            path.parent().context("missing new library directory")?, false)?;
        let leaf = path.file_name().and_then(|name| name.to_str())
            .context("invalid new library filename")?;
        drop(reservation.open_verified_peer(leaf, parent.identity()?,
            reservation.source_identity(leaf)?, 0)?);
        Self::initialize_preview_file(path, selection)
    }

    fn initialize_preview_file(path: &Path,
        selection: Option<respire_core_sdk::profiles::Selection>) -> Result<Self> {
        let known = references()?;
        let mut db = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        db.execute_batch("PRAGMA foreign_keys=ON")?;
        witness::register_witness_functions(&db)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        ensure!(
            schema_version::require_supported(&tx)? == 0 && admission::definitions(&tx)?.is_empty(),
            "fresh destination changed"
        );
        all_steps(&tx)?;
        initialize(&tx)?;
        if let Some(model) = selection {
            super::super::retrieval::write_active_selection(&tx, &model, &serde_json::to_string(&model)?)?;
        }
        check_foreign_keys(&tx)?;
        tx.pragma_update(None, "user_version", schema_version::PREVIEW)?;
        ensure!(
            admission::inspect(&tx, known)? == Route::Current,
            "invalid fresh Preview catalog"
        );
        tx.commit()?;
        db.execute_batch("PRAGMA journal_mode=WAL")?;
        drop(db);
        Self::open_existing(path)
    }
}
