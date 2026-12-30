//! One transactional converter for authenticated private startup/restore copies.
use super::{catalog, entries, schema, schema_version, startup_schema, witness, LocalStore};
use crate::{MemoryEngine, MemoryEntry, SessionKeys, StoredMemory};
use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use std::path::Path;

impl LocalStore {
    /// Inspect before requesting credentials; future, corrupt and unsupported
    /// files are errors, rather than an apparently locked legacy library.
    pub fn plaintext_upgrade_required(path: &Path) -> Result<bool> {
        match std::fs::symlink_metadata(path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            metadata => {
                let metadata = metadata?;
                ensure!(metadata.is_file() && !metadata.file_type().is_symlink(), "unsafe legacy database path");
            }
        }
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
        let version = schema_version::require_supported(&db)?;
        if version == schema_version::PLAINTEXT {
            entries::validate_plaintext_schema(&db)?;
            return Ok(false);
        }
        schema::validate_existing_memory_schema(&db)?;
        let exists = db.prepare("SELECT 1 FROM sqlite_schema WHERE type='table' AND name='memories'")?.exists([])?;
        let check: String = db.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
        ensure!(check == "ok", "legacy library failed SQLite quick_check");
        Ok(exists)
    }

    /// Upgrade an unopened library while its caller holds the profile LibraryLock.
    /// Preserve the authenticated pre-DDL image and publish through the same
    /// SQLite page transaction as restore; no business writer is admitted here.
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub fn upgrade_plaintext_library(path: &Path, keys: &SessionKeys)
        -> Result<Option<super::migration_backup::RestoreOutcome>> {
        use super::migration_backup;
        use respire_spawn::owner_credential::MigrationCopy;
        let mut source = Connection::open_with_flags(path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
        if schema_version::require_supported(&source)? == schema_version::PLAINTEXT {
            entries::validate_plaintext_schema(&source)?;
            return Ok(None);
        }
        let fence = source.transaction_with_behavior(TransactionBehavior::Immediate)?;
        schema::validate_existing_memory_schema(&fence)?;
        let suffix = format!("{}-{}", chrono::Utc::now().format("%Y%m%dT%H%M%S"), uuid::Uuid::new_v4().simple());
        let backup = migration_backup::publish_before_ddl(path, schema_version::PLAINTEXT, &suffix)?;
        let parent = path.parent().context("upgrade requires a database parent")?.canonicalize()?;
        let stage = MigrationCopy::create(&parent, &format!(".plaintext-upgrade-{suffix}.pending"))?;
        {
            let original = Connection::open_with_flags(&backup, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
            let mut copy = Connection::open_with_flags(stage.path(), OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
            copy.execute_batch("PRAGMA journal_mode=MEMORY;")?;
            migration_backup::copy_and_check(&original, &mut copy)?;
            copy.execute_batch("PRAGMA journal_mode=DELETE;")?;
            copy.close().map_err(|(_, error)| error)?;
        }
        Self::upgrade_plaintext_snapshot(stage.path(), keys)?;
        std::fs::OpenOptions::new().read(true).write(true).open(stage.path())?.sync_all()?;
        // SQLite Backup owns its destination transaction. LibraryLock remains
        // held by the caller across this handoff and the subsequent reopen.
        fence.rollback()?;
        let outcome = migration_backup::restore_pages_with(&source, path, stage.path(), || Ok(()))?;
        drop(source);
        Ok(Some(outcome))
    }

    /// The caller owns the detached copy and authenticates its original image.
    /// This never opens or creates a live library, reseals history, or publishes files.
    pub fn upgrade_plaintext_snapshot(path: &Path, keys: &SessionKeys) -> Result<()> {
        let mut db = Connection::open_with_flags(path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
        let version = schema_version::require_supported(&db)?;
        if version == schema_version::PLAINTEXT {
            return entries::validate_plaintext_schema(&db);
        }
        witness::register_witness_functions(&db)?;
        db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA busy_timeout=30000;")?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        schema::validate_existing_memory_schema(&tx)?;
        startup_schema::validate_legacy_replacements(&tx)?;
        ensure!(tx.prepare("SELECT 1 FROM sqlite_schema WHERE type='table' AND name='memories'")?.exists([])?,
            "legacy conversion requires an existing library");
        let parent_exists = tx.prepare("SELECT 1 FROM pragma_table_info('memories') WHERE name='parent_id'")?.exists([])?;
        let replacement_exists = tx.prepare("SELECT 1 FROM pragma_table_info('memories') WHERE name='superseded_by'")?.exists([])?;
        let original_dirty = tx.prepare("SELECT 1 FROM pragma_table_info('memories') WHERE name='dirty'")?.exists([])?;
        let original_queue = tx.prepare("SELECT 1 FROM sqlite_schema WHERE type='table' AND name='sync_outbox'")?.exists([])?;
        ensure!(original_dirty || original_queue || !tx.prepare("SELECT 1 FROM memories LIMIT 1")?.exists([])?,
            "legacy library has no original dirty state or queue; use its original client before conversion");
        startup_schema::schema_steps(&tx)?;
        let missing_head: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM memories m WHERE m.dirty=1
            AND NOT EXISTS(SELECT 1 FROM sync_outbox o WHERE o.id=m.id AND o.user=m.user
                AND o.ciphertext=m.ciphertext AND o.nonce=m.nonce AND o.updated_at=m.updated_at
                AND o.deleted=m.deleted AND o.state='pending'
                AND o.seq=(SELECT MAX(p.seq) FROM sync_outbox p WHERE p.id=m.id AND p.state='pending')))", [], |row| row.get(0))?;
        ensure!(!missing_head, "legacy dirty head is not retained in its queue; resolve it with the original client before conversion");
        entries::add_plaintext_columns(&tx)?;
        // Backfill is representation conversion, not a business UPDATE. Restore
        // every source trigger before installing the canonical v2 replacements.
        let triggers = tx.prepare("SELECT name,sql FROM sqlite_schema WHERE type='trigger'
            AND tbl_name IN ('memories','sync_outbox') ORDER BY rowid")?
            .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (name, _) in &triggers {
            tx.execute_batch(&format!("DROP TRIGGER \"{}\"", name.replace('"', "\"\"")))?;
        }
        tx.execute("UPDATE sync_outbox SET local_version=seq", [])?;
        let mut backfill = tx.prepare(&backfill_sql())?;
        let mut after = None;
        loop {
            let filter = if after.is_some() { " WHERE id>?1" } else { "" };
            let sql = format!("{}{filter} ORDER BY id LIMIT 256", catalog::MEMORY_SELECT);
            let batch = tx.prepare(&sql)?.query_map(rusqlite::params_from_iter(after.iter()), Self::row_to_memory)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            if batch.is_empty() { break; }
            for stored in &batch {
                let mut entry = decode(keys, stored, parent_exists).with_context(|| format!("legacy entry {} cannot be converted", stored.id))?;
                if replacement_exists {
                    let previous: Option<String> = tx.query_row("SELECT superseded_by FROM memories WHERE id=?1",
                        [&stored.id], |row| row.get(0))?;
                    let previous = previous.unwrap_or_default();
                    if stored.ciphertext.is_empty() { entry.superseded_by = previous; }
                    else { ensure!(previous == entry.superseded_by, "legacy replacement differs from its authenticated payload: {}", stored.id); }
                }
                let head: Option<(i64, String, String, String, String, bool)> = tx.query_row(
                    "SELECT seq,user,ciphertext,nonce,updated_at,deleted FROM sync_outbox
                     WHERE id=?1 ORDER BY seq DESC LIMIT 1", [&stored.id],
                    |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?,row.get(5)?))).optional()?;
                let version = match head {
                    Some((seq, owner, cipher, nonce, stamp, deleted)) if owner == stored.user
                        && cipher == stored.ciphertext && nonce == stored.nonce
                        && stamp == stored.updated_at && deleted == stored.deleted => seq,
                    _ => tx.query_row::<i64, _, _>("SELECT COALESCE(MAX(seq),0) FROM sync_outbox WHERE id=?1",
                        [&stored.id], |row| row.get(0))?.checked_add(1).context("legacy local version overflow")?,
                };
                let protected = if !stored.deleted
                    && (stored.local_importance == "trivial" || entry.importance == "trivial") {
                    Some(Self::legacy_diary_protected(&tx, &stored.id, None)?)
                } else { None };
                backfill.execute(params![entry.id,serde_json::to_string(&entry)?,
                    serde_json::to_string(&entry.unknown_fields)?,
                    entry.content.chars().take(500).collect::<String>(),version])?;
                if let Some(protected) = protected {
                    ensure!(protected == Self::plaintext_diary_protected(&tx, &stored.id)?,
                        "legacy diary conflict protection cannot be represented without rewriting history: {}", stored.id);
                }
            }
            after = batch.last().map(|row| row.id.clone());
        }
        drop(backfill);
        for (_, sql) in triggers { tx.execute_batch(&sql)?; }
        entries::install_plaintext_triggers(&tx)?;
        tx.pragma_update(None, "user_version", schema_version::PLAINTEXT)?;
        entries::validate_plaintext_schema(&tx)?;
        let check: String = tx.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
        ensure!(check == "ok", "converted library failed SQLite quick_check");
        tx.commit()?;
        Ok(())
    }
}

fn decode(keys: &SessionKeys, stored: &StoredMemory, parent_exists: bool) -> Result<MemoryEntry> {
    if !stored.ciphertext.is_empty() {
        return if parent_exists { MemoryEngine::open(keys, stored) } else {
            crate::memory::engine::hydrate_entry(keys, &mut stored.clone())
        };
    }
    ensure!(stored.deleted && stored.nonce.is_empty(), "live entry has no authenticated body");
    ensure!(stored.local_title.is_empty() && stored.local_content_head.is_empty(),
        "deleted entry retains text without its authenticated body");
    // A genuinely purged tombstone has no recoverable payload or payload author.
    let mut entry: MemoryEntry = serde_json::from_value(serde_json::json!({
        "id":stored.id,"kind":respire_protocol::Kind::from_str(&stored.local_kind),
        "tags":stored.local_tags.split(',').map(str::trim).filter(|tag| !tag.is_empty()).collect::<Vec<_>>(),
        "title":stored.local_title,"content":"","user":"","computer":stored.local_computer,
        "project":stored.local_project,"created_at":stored.local_created_at,"updated_at":"",
        "emotion":-1,"parent_id":stored.local_parent_id,"importance":stored.local_importance,
        "device":stored.local_device,"modified_by":stored.local_modified_by,
    }))?;
    entry.metadata = stored.local_meta.clone();
    Ok(entry)
}

fn backfill_sql() -> String {
    // Invert the shared catalog mapping without invoking a business UPDATE
    // policy: original wire, dirty state, clock and derived bytes stay intact.
    let fields = catalog::entry_fields().filter(|(name, _, _)| *name != "id")
        .map(|(name, column, _)| {
            let value = format!("json_extract(?2,'$.{name}')");
            let value = match name {
                "supersedes" | "superseded_by" => format!("COALESCE({value},'')"),
                "see_also" | "source_refs" => format!("COALESCE({value},'[]')"),
                "memory_contract" => format!("COALESCE({value},0)"),
                _ => value,
            };
            format!("{column}={value}")
        }).collect::<Vec<_>>().join(",");
    format!("UPDATE memories SET {fields},kind=lower(json_extract(?2,'$.kind')),
        extras=?3,content_head=?4,local_version=?5 WHERE id=?1")
}
