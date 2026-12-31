//! One transactional converter for authenticated detached library copies.
use super::{catalog, entries, schema, schema_version, startup_schema, witness, LocalStore};
use crate::{MemoryEngine, MemoryEntry, SessionKeys, StoredMemory};
use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use std::path::Path;

impl LocalStore {
    /// Older writers must never receive a plaintext image, including transitional v2.
    pub fn plaintext_restore_target(live: &Connection, staged: &Path) -> Result<bool> {
        if schema_version::initialized_plaintext(live)? { return Ok(true); }
        let source = Connection::open_with_flags(staged,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
        schema_version::require_legacy_writer(&source)?;
        Ok(false)
    }

    pub const PLAINTEXT_VERSION: i64 = schema_version::PLAINTEXT;

    /// The caller owns the detached copy and authenticates its original image.
    /// This never opens or creates a live library, reseals history, or publishes files.
    /// Retain the verified connection without selecting the staging directory as a Core root.
    pub fn upgrade_plaintext_snapshot(path: &Path, keys: &SessionKeys) -> Result<Self> {
        let mut db = Connection::open_with_flags(path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
        Self::convert_snapshot(&mut db, keys)?;
        Ok(Self { connection: db, plaintext: true })
    }

    /// Restore the destination's model policy before any staged content reaches Core.
    pub fn restore_index_selection(&self, selection: Option<&respire_core_sdk::profiles::Selection>) -> Result<()> {
        let tx = self.connection.unchecked_transaction()?;
        if let Some(selection) = selection {
            super::retrieval::write_active_selection(&tx, selection, &serde_json::to_string(selection)?)?;
        } else {
            tx.execute("DELETE FROM meta WHERE key IN (?1,'retrieval_model','embedding_pending_selection_v1','embedding_pending_task_v1')",
                [respire_core_sdk::profiles::ACTIVE_SELECTION_KEY])?;
        }
        tx.commit()?;
        Ok(())
    }

    fn convert_snapshot(db: &mut Connection, keys: &SessionKeys) -> Result<()> {
        let version = schema_version::require_supported(db)?;
        witness::register_witness_functions(db)?;
        db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA busy_timeout=30000;")?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if version == schema_version::PLAINTEXT {
            entries::validate_plaintext_schema(&tx)?;
            return Self::commit_conversion(tx, keys);
        }
        let legacy = version < schema_version::PLAINTEXT_V2;
        let columns = if legacy {
            Some(Self::prepare_legacy(&tx)?)
        } else {
            entries::validate_plaintext_schema(&tx)?;
            None
        };
        entries::add_clear_state_columns(&tx)?;
        // Backfill is representation conversion, not a business UPDATE. Restore
        // every source trigger before installing the current plaintext replacements.
        let triggers = tx.prepare("SELECT name,sql FROM sqlite_schema WHERE type='trigger'
            AND tbl_name IN ('memories','sync_outbox') ORDER BY rowid")?
            .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (name, _) in &triggers {
            tx.execute_batch(&format!("DROP TRIGGER \"{}\"", name.replace('"', "\"\"")))?;
        }
        if let Some((parent, replacement)) = columns {
            Self::backfill_legacy(&tx, keys, parent, replacement)?;
        } else {
            let retained = Self::retained_content_predicate();
            tx.execute(&format!("UPDATE memories SET local_purged=NULL WHERE deleted=1 AND NOT ({retained})"), [])?;
        }
        classify_queued_clearing(&tx, legacy)?;
        for (_, sql) in triggers { tx.execute_batch(&sql)?; }
        entries::install_plaintext_triggers(&tx, true)?;
        tx.pragma_update(None, "user_version", schema_version::PLAINTEXT)?;
        entries::validate_plaintext_schema(&tx)?;
        Self::commit_conversion(tx, keys)
    }

    fn prepare_legacy(tx: &Connection) -> Result<(bool, bool)> {
        let parent_exists = tx.prepare("SELECT 1 FROM pragma_table_info('memories') WHERE name='parent_id'")?.exists([])?;
        let replacement_exists = tx.prepare("SELECT 1 FROM pragma_table_info('memories') WHERE name='superseded_by'")?.exists([])?;
        schema::validate_existing_memory_schema(tx)?;
        startup_schema::validate_legacy_replacements(tx)?;
        ensure!(tx.prepare("SELECT 1 FROM sqlite_schema WHERE type='table' AND name='memories'")?.exists([])?,
            "legacy conversion requires an existing library");
        let original_dirty = tx.prepare("SELECT 1 FROM pragma_table_info('memories') WHERE name='dirty'")?.exists([])?;
        let original_queue = tx.prepare("SELECT 1 FROM sqlite_schema WHERE type='table' AND name='sync_outbox'")?.exists([])?;
        ensure!(original_dirty || original_queue || !tx.prepare("SELECT 1 FROM memories LIMIT 1")?.exists([])?,
            "legacy library has no original dirty state or queue; use its original client before conversion");
        startup_schema::schema_steps(tx)?;
        let missing_head: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM memories m WHERE m.dirty=1
            AND NOT EXISTS(SELECT 1 FROM sync_outbox o WHERE o.id=m.id AND o.user=m.user
                AND o.ciphertext=m.ciphertext AND o.nonce=m.nonce AND o.updated_at=m.updated_at
                AND o.deleted=m.deleted AND o.state='pending'
                AND o.seq=(SELECT MAX(p.seq) FROM sync_outbox p WHERE p.id=m.id)))", [], |row| row.get(0))?;
        ensure!(!missing_head, "legacy dirty head is not retained in its queue; resolve it with the original client before conversion");
        entries::add_plaintext_columns(tx)?;
        Ok((parent_exists, replacement_exists))
    }

    fn backfill_legacy(tx: &Connection, keys: &SessionKeys, parent_exists: bool, replacement_exists: bool) -> Result<()> {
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
                    Some(Self::legacy_diary_protected(tx, &stored.id, None)?)
                } else { None };
                backfill.execute(params![entry.id,serde_json::to_string(&entry)?,
                    serde_json::to_string(&entry.unknown_fields)?,
                    entry.content.chars().take(500).collect::<String>(),version,stored.ciphertext.is_empty()])?;
                if let Some(protected) = protected {
                    ensure!(protected == Self::plaintext_diary_protected(tx, &stored.id)?,
                        "legacy diary conflict protection cannot be represented without rewriting history: {}", stored.id);
                }
            }
            after = batch.last().map(|row| row.id.clone());
        }
        Ok(())
    }

    /// Consume the saved version, even if the current memory has changed or disappeared.
    pub fn take_receipt_entry(receipt: &mut serde_json::Value,
        open: impl FnOnce(&StoredMemory) -> Result<MemoryEntry>) -> Result<MemoryEntry> {
        let fields = receipt.as_object_mut().context("invalid memory receipt")?;
        let snapshot = fields.remove("snapshot").context("missing receipt snapshot")?;
        let Some(parent) = fields.remove("parent_id") else {
            return Ok(serde_json::from_value(snapshot)?);
        };
        let mut stored: StoredMemory = serde_json::from_value(snapshot)?;
        stored.local_parent_id = serde_json::from_value(parent)?;
        open(&stored)
    }

    fn commit_conversion(tx: rusqlite::Transaction<'_>, keys: &SessionKeys) -> Result<()> {
        convert_receipts(&tx, keys)?;
        let check: String = tx.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
        ensure!(check == "ok", "converted library failed SQLite quick_check");
        tx.commit()?;
        Ok(())
    }
}

fn classify_queued_clearing(db: &Connection, legacy_wire: bool) -> Result<()> {
    // Derive the old clear image from the actual clearing list and shared payload
    // mapping. Missing snapshot fields are unknown, never evidence of clearing.
    let clear = LocalStore::content_clear_values(true);
    let fields = catalog::entry_fields().filter_map(|(name, column, json)| {
        let (_, value) = clear.iter().find(|(field, _)| *field == column)?;
        Some(format!("'{name}',{}", if json { format!("json({value})") } else { (*value).to_owned() }))
    }).collect::<Vec<_>>().join(",");
    let raw: String = db.query_row(&format!("SELECT json_object({fields})"), [], |row| row.get(0))?;
    let expected: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&raw)?;
    let classify = |row: &rusqlite::Row<'_>| {
        let seq: i64 = row.get(0)?;
        let entry: Option<String> = row.get(1)?;
        let extras: Option<String> = row.get(2)?;
        let state = match entry {
            None => legacy_wire.then_some(true), // Legacy wire has an explicit purge; a missing v2 snapshot is unknown.
            Some(raw) => {
                let known = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&raw).ok();
                let extras = extras.as_deref().and_then(|raw| serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(raw).ok());
                let retained = known.as_ref().is_some_and(|known| expected.iter().any(|(name, clear)| {
                    known.get(name).is_some_and(|value| if value.is_number() && clear.is_number() {
                        value.as_f64() != clear.as_f64()
                    } else { value != clear })
                })) || extras.as_ref().is_some_and(|fields| !fields.is_empty());
                retained.then_some(false)
            }
        };
        Ok((seq, state))
    };
    // Finish each SQLite scan before writing to the same table. Buffer only flags.
    let mut scan = db.prepare("SELECT seq,entry,extras FROM sync_outbox WHERE seq>=?1 AND deleted=1
        AND (entry IS NOT NULL OR (ciphertext='' AND nonce='')) ORDER BY seq LIMIT 256")?;
    let mut update = db.prepare("UPDATE sync_outbox SET local_purged=?2 WHERE seq=?1")?;
    let mut next = Some(i64::MIN);
    while let Some(first) = next {
        let batch = scan.query_map([first], classify)?.collect::<rusqlite::Result<Vec<_>>>()?;
        next = batch.last().and_then(|(seq, _)| seq.checked_add(1));
        for (seq, state) in batch {
            update.execute(params![seq, state])?;
        }
    }
    Ok(())
}

fn convert_receipts(db: &Connection, keys: &SessionKeys) -> Result<()> {
    let mut after = String::new();
    loop {
        let batch = db.prepare("SELECT key,value FROM meta WHERE key GLOB 'v1_memory_receipt_*'
            AND key>?1 ORDER BY key LIMIT 256")?.query_map([&after], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?.collect::<rusqlite::Result<Vec<_>>>()?;
        if batch.is_empty() { return Ok(()); }
        for (key, raw) in &batch {
            let mut receipt: serde_json::Value = serde_json::from_str(raw)
                .with_context(|| format!("invalid historical receipt {key}"))?;
            let legacy = receipt.get("parent_id").is_some();
            let entry = LocalStore::take_receipt_entry(&mut receipt, |stored| MemoryEngine::open(keys, stored))
                .with_context(|| format!("invalid historical receipt {key}"))?;
            if !legacy { continue; }
            receipt["snapshot"] = serde_json::to_value(entry)?;
            db.execute("UPDATE meta SET value=?2 WHERE key=?1", params![key, serde_json::to_string(&receipt)?])?;
        }
        after = batch.last().context("receipt batch is empty")?.0.clone();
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
        extras=?3,content_head=?4,local_version=?5,local_purged=?6 WHERE id=?1")
}
