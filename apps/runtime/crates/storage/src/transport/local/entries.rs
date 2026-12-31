use super::*;
use respire_protocol::MemoryEntry;

#[cfg(test)]
#[path = "plaintext_tests.rs"]
mod plaintext_tests;

/// The owner and local revision belong to the row, independently of the payload author.
pub struct LocalEntry {
    pub entry: MemoryEntry,
    pub owner: String,
    pub deleted: bool,
    pub version: Option<i64>,
}

impl LocalStore {
    pub(super) fn content_clear_values(plaintext: bool) -> Vec<(&'static str, &'static str)> {
        let mut values = vec![("ciphertext", "''"), ("nonce", "''"), ("embedding_enc", "''"),
            ("embedding", "NULL"), ("title", "''"), ("content_head", "''"),
            ("tags", if plaintext { "'[]'" } else { "''" }), ("project", "''"), ("computer", "''")];
        if plaintext {
            values.extend([("content", "''"), ("emotion", "-1"), ("supersedes", "''"),
                ("superseded_by", "''"), ("see_also", "'[]'"), ("extras", "'{}'"),
                ("payload_user", "''"), ("payload_updated_at", "''")]);
        }
        values
    }

    pub(super) fn retained_content_predicate() -> String {
        Self::content_clear_values(true).iter()
            .map(|(column, value)| format!("{column} IS NOT {value}"))
            .collect::<Vec<_>>().join(" OR ")
    }


    /// Save one complete local version through the same row/chunk transaction.
    /// None requires a new ID; otherwise the exact prior version must still exist.
    pub fn put_entry(&self, entry: &MemoryEntry, owner: &str, sync_stamp: &str,
        deleted: bool, expected_version: Option<i64>) -> Result<i64> {
        self.put_entry_with_artifact(entry, owner, sync_stamp, deleted, expected_version, Vec::new())
    }

    /// Prepare outside SQLite's writer. The row and its locator publish in one savepoint.
    pub fn save_entry<E: crate::memory::search::Embedder>(&self, keys: &crate::SessionKeys,
        embedder: &E, entry: &MemoryEntry, owner: &str, expected_version: Option<i64>) -> Result<()> {
        if !self.plaintext {
            let sealed = crate::MemoryEngine::seal(keys, embedder, entry, owner)?;
            self.put(&sealed)?;
            return Ok(());
        }
        let artifact = if respire_core_sdk::indexing_deferred() {
            Vec::new()
        } else {
            embedder.prepare(entry)?.artifact
        };
        self.put_entry_with_artifact(entry, owner, &entry.updated_at, false, expected_version, artifact)?;
        Ok(())
    }

    fn put_entry_with_artifact(&self, entry: &MemoryEntry, owner: &str, sync_stamp: &str,
        deleted: bool, expected_version: Option<i64>, artifact: Vec<u8>) -> Result<i64> {
        let immediate = self.connection.is_autocommit().then(||
            rusqlite::Transaction::new_unchecked(&self.connection, rusqlite::TransactionBehavior::Immediate)).transpose()?;
        let current: Option<i64> = self.connection.query_row(
            "SELECT local_version FROM memories WHERE id=?1", [&entry.id], |row| row.get(0)).optional()?;
        if current != expected_version { return Err(MemorySourceChanged.into()); }
        let mut memory = Self::entry_projection(entry, owner, sync_stamp, deleted)?;
        memory.local_artifact = artifact;
        self.put_record_policy(&memory, true, true, Some(entry), false)?;
        let version = self.connection.query_row("SELECT local_version FROM memories WHERE id=?1",
            [&entry.id], |row| row.get(0))?;
        if let Some(immediate) = immediate { immediate.commit()?; }
        Ok(version)
    }

    pub(super) fn entry_projection(entry: &MemoryEntry, owner: &str, sync_stamp: &str,
        deleted: bool) -> Result<StoredMemory> {
        let mut memory = StoredMemory::new_pending(entry.id.clone(), owner.to_owned());
        memory.updated_at = sync_stamp.to_owned();
        memory.deleted = deleted;
        memory.local_kind = entry.kind.as_str().to_owned();
        memory.local_tags = serde_json::to_string(&entry.tags)?;
        memory.local_title = entry.title.clone();
        memory.local_project = entry.project.clone();
        memory.local_computer = entry.computer.clone();
        memory.local_created_at = entry.created_at.clone();
        memory.local_parent_id = entry.parent_id.clone();
        memory.local_content_head = entry.content.chars().take(500).collect();
        memory.local_importance = entry.importance.clone();
        memory.local_device = entry.device.clone();
        memory.local_modified_by = entry.modified_by.clone();
        memory.local_meta = entry.metadata.clone();
        Ok(memory)
    }

    /// Narrow the catalog before the caller applies title and short-ID precedence.
    pub fn prefix_candidates(&self, input: &str) -> Result<Vec<StoredMemory>> {
        let prefix = input.trim_start_matches('#');
        if let Some(exact) = self.active_memory_exact(prefix)? {
            return Ok(vec![exact]);
        }
        let sql = format!("{} WHERE deleted=0 AND (title=?1 OR substr(id,1,8)=substr(?1,1,8))",
            catalog::MEMORY_SELECT);
        let mut statement = self.connection.prepare(&sql)?;
        let rows = statement.query_map([prefix], Self::row_to_memory)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn entry(&self, id: &str) -> Result<Option<(MemoryEntry, i64)>> {
        self.plaintext_entry(id)?.map(|(record, _)| {
            Ok((record.entry, record.version.context("missing plaintext version")?))
        }).transpose()
    }

    /// Fetch the body and edit precondition from the same SQLite row.
    pub fn read_entry(&self, keys: &crate::SessionKeys, id: &str) -> Result<Option<LocalEntry>> {
        if !self.plaintext {
            return self.memory_exact(id)?.map(|row| Ok(LocalEntry {
                entry: crate::MemoryEngine::open(keys, &row)?,
                owner: row.user,
                deleted: row.deleted,
                version: None,
            })).transpose();
        }
        let Some((record, purged)) = self.plaintext_entry(id)? else { return Ok(None) };
        anyhow::ensure!(purged == Some(false), "this version has no verified restorable content");
        Ok(Some(record))
    }

    fn plaintext_entry(&self, id: &str) -> Result<Option<(LocalEntry, Option<bool>)>> {
        let sql = format!("SELECT {},extras,local_version,user,deleted,local_purged FROM memories m WHERE id=?1",
            catalog::entry_json("m"));
        let mut statement = self.connection.prepare(&sql)?;
        let mut rows = statement.query([id])?;
        let Some(row) = rows.next()? else { return Ok(None) };
        Self::decode_local_row(row).map(Some)
    }

    fn decode_local_row(row: &rusqlite::Row<'_>) -> Result<(LocalEntry, Option<bool>)> {
        let record = LocalEntry {
            entry: decode_entry(row.get_ref(0)?.as_str()?, row.get_ref(1)?.as_str()?)?,
            version: Some(row.get(2)?),
            owner: row.get(3)?,
            deleted: row.get(4)?,
        };
        Ok((record, row.get(5)?))
    }

    /// Resolve selected live bodies in catalog order under the selection's WAL snapshot.
    pub fn selected_entries(&self, select: impl FnOnce(&Self) -> Result<Vec<StoredMemory>>)
        -> Result<(Vec<StoredMemory>, Vec<LocalEntry>)> {
        let _snapshot = self.connection.is_autocommit()
            .then(|| self.connection.unchecked_transaction()).transpose()?;
        let selected = select(self)?;
        let entries = self.live_bodies(selected.iter())?;
        Ok((selected, entries))
    }

    pub(super) fn live_bodies<'a>(&self, selected: impl Iterator<Item = &'a StoredMemory> + Clone)
        -> Result<Vec<LocalEntry>> {
        // Encrypted catalog rows already carry their complete source.
        if !self.plaintext { return Ok(Vec::new()); }
        let ids: Vec<_> = selected.clone().map(|row| &row.id).collect();
        if ids.is_empty() { return Ok(Vec::new()); }
        let sql = format!("SELECT {},extras,local_version,user,deleted,local_purged
            FROM json_each(?1) ids CROSS JOIN memories m ON m.id=ids.value ORDER BY ids.key",
            catalog::entry_json("m"));
        let mut statement = self.connection.prepare(&sql)?;
        let mut rows = statement.query([serde_json::to_string(&ids)?])?;
        let mut entries = Vec::with_capacity(ids.len());
        for source in selected {
            let (record, purged) = Self::decode_local_row(rows.next()?.context("missing selected entry")?)?;
            anyhow::ensure!(record.entry.id == source.id && record.owner == source.user
                && !record.deleted && purged == Some(false), MemorySourceChanged);
            entries.push(record);
        }
        Ok(entries)
    }

    pub fn catalog_rows(&self, include_deleted: bool) -> Result<Vec<StoredMemory>> {
        let mut statement = self.catalog_statement(include_deleted)?;
        let rows = statement.query_map([], Self::row_to_memory)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn is_plaintext(&self) -> bool { self.plaintext }
}

pub(super) fn decode_entry(known: &str, extras: &str) -> Result<MemoryEntry> {
    let mut entry: MemoryEntry = serde_json::from_str(known)?;
    entry.unknown_fields = serde_json::from_str(extras)?;
    Ok(entry)
}

pub(super) fn validate_plaintext_schema(db: &Connection) -> Result<()> {
    let clear_state = schema_version::require_supported(db)? == schema_version::PLAINTEXT;
    let state = if clear_state { ",local_purged" } else { "" };
    db.prepare(&format!("SELECT {},extras,local_version{state} FROM memories m LIMIT 0", catalog::entry_json("m")))?;
    db.prepare(&format!("SELECT local_version,entry,extras{state} FROM sync_outbox LIMIT 0"))?;
    anyhow::ensure!(!startup_schema::requires_repair(db)?, "plaintext library schema requires verified restore");
    let reference = Connection::open_in_memory()?;
    witness::register_witness_functions(&reference)?;
    startup_schema::all_steps(&reference)?;
    add_plaintext_columns(&reference)?;
    if clear_state { add_clear_state_columns(&reference)?; }
    install_plaintext_triggers(&reference, clear_state)?;
    for name in ["sync_capture_insert", "sync_capture_update", "memory_revision_update",
        "local_version_update", "plaintext_required", "witness_source_insert_v1",
        "witness_source_update_v1", "witness_source_delete_v1"] {
        let read = |connection: &Connection| -> Result<Option<String>> {
            Ok(connection.query_row("SELECT sql FROM sqlite_schema WHERE type='trigger' AND name=?1",
                [name], |row| row.get(0)).optional()?)
        };
        anyhow::ensure!(read(db)? == read(&reference)?, "plaintext library trigger {name} requires verified restore");
    }
    Ok(())
}

pub(super) fn entry_changed(old: &str, new: &str, clear_state: bool) -> String {
    let mut columns = vec!["user", "updated_at", "deleted", "kind", "tags", "title", "project", "computer",
        "created_at", "parent_id", "importance", "device", "modified_by", "memory_contract",
        "summary", "source_refs", "valid_until", "review_at", "artifact", "verification",
        "content", "emotion", "supersedes", "superseded_by", "see_also", "extras", "payload_user", "payload_updated_at"];
    if clear_state { columns.push("local_purged"); }
    columns.iter().map(|column| format!("{old}.{column} IS NOT {new}.{column}")).collect::<Vec<_>>().join(" OR ")
}

pub(super) fn install_plaintext_schema(db: &Connection) -> Result<()> {
    add_plaintext_columns(db)?;
    add_clear_state_columns(db)?;
    install_plaintext_triggers(db, true)
}

pub(super) fn add_clear_state_columns(db: &Connection) -> Result<()> {
    db.execute_batch("ALTER TABLE memories ADD COLUMN local_purged INTEGER DEFAULT 0 CHECK(local_purged IN (0,1));
        ALTER TABLE sync_outbox ADD COLUMN local_purged INTEGER DEFAULT 0 CHECK(local_purged IN (0,1));")?;
    Ok(())
}

pub(super) fn add_plaintext_columns(db: &Connection) -> Result<()> {
    let columns = db.prepare("SELECT name FROM pragma_table_info('memories')")?
        .query_map([], |row| row.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    for (column, kind) in [
        ("content", "TEXT"), ("emotion", "REAL NOT NULL DEFAULT -1"),
        ("supersedes", "TEXT NOT NULL DEFAULT ''"), ("superseded_by", "TEXT NOT NULL DEFAULT ''"),
        ("see_also", "TEXT NOT NULL DEFAULT '[]'"), ("extras", "TEXT NOT NULL DEFAULT '{}'"),
        ("payload_user", "TEXT NOT NULL DEFAULT ''"), ("payload_updated_at", "TEXT NOT NULL DEFAULT ''"),
        ("local_version", "INTEGER NOT NULL DEFAULT 0"),
    ] {
        if !columns.iter().any(|name| name == column) {
            db.execute_batch(&format!("ALTER TABLE memories ADD COLUMN {column} {kind};"))?;
        }
    }
    db.execute_batch("ALTER TABLE sync_outbox ADD COLUMN local_version INTEGER;
        ALTER TABLE sync_outbox ADD COLUMN entry TEXT;
        ALTER TABLE sync_outbox ADD COLUMN extras TEXT;
        CREATE INDEX IF NOT EXISTS plaintext_sync_inbox_object ON sync_inbox(epoch,id);")?;
    Ok(())
}

pub(super) fn install_plaintext_triggers(db: &Connection, clear_state: bool) -> Result<()> {
    db.execute_batch("
        DROP TRIGGER sync_capture_insert; DROP TRIGGER sync_capture_update;
        DROP TRIGGER memory_revision_update;
        DROP TRIGGER IF EXISTS plaintext_required; DROP TRIGGER IF EXISTS local_version_update;")?;
    let changed = entry_changed("OLD", "NEW", clear_state);
    let snapshot = catalog::entry_json("NEW");
    let snapshot = if clear_state { format!("CASE WHEN NEW.local_purged=1 THEN NULL ELSE {snapshot} END") } else { snapshot };
    let (column, value) = if clear_state { (",local_purged", ",NEW.local_purged") } else { ("", "") };
    for (name, event, condition, version) in [
        ("insert", "INSERT", "NEW.dirty=1".to_owned(), "NEW.local_version"),
        ("update", "UPDATE", format!("NEW.dirty=1 AND ({changed})"),
            "CASE WHEN NEW.local_version=OLD.local_version THEN OLD.local_version+1 ELSE NEW.local_version END"),
    ] {
        db.execute_batch(&format!("CREATE TRIGGER sync_capture_{name} AFTER {event} ON memories WHEN {condition}
            BEGIN INSERT INTO sync_outbox(op_id,id,base_rev,parent_op_id,user,ciphertext,nonce,updated_at,deleted,local_version,entry,extras{column})
            VALUES(lower(hex(randomblob(16))),NEW.id,(SELECT rev FROM sync_base WHERE id=NEW.id),
                (SELECT op_id FROM sync_outbox WHERE id=NEW.id AND state='pending' ORDER BY seq DESC LIMIT 1),
                NEW.user,'','',NEW.updated_at,NEW.deleted,{version},{snapshot},NEW.extras{value}); END;"))?;
    }
    db.execute_batch(&format!("CREATE TRIGGER plaintext_required BEFORE INSERT ON memories WHEN NEW.content IS NULL
        BEGIN SELECT RAISE(ABORT,'complete plaintext entry required'); END;
        CREATE TRIGGER memory_revision_update AFTER UPDATE ON memories WHEN {changed}
        BEGIN UPDATE meta SET value=lower(hex(randomblob(16))) WHERE key='memory_revision_v1'; END;
        CREATE TRIGGER local_version_update AFTER UPDATE ON memories
        WHEN NEW.local_version=OLD.local_version AND ({changed})
        BEGIN UPDATE memories SET local_version=OLD.local_version+1 WHERE id=NEW.id; END;"))?;
    // Reuse the registered canonical witness functions and historical event chain.
    let fields = ["content", "emotion", "supersedes", "superseded_by", "see_also", "extras", "payload_user", "payload_updated_at",
        "memory_contract", "summary", "source_refs", "valid_until", "review_at", "artifact", "verification"];
    let mut witness = include_str!("witness_schema.sql").to_owned();
    for side in ["NEW", "OLD"] {
        let values = fields.iter().map(|field| format!("{side}.{field}")).collect::<Vec<_>>().join(",");
        witness = witness.replace(&format!("{side}.content_head"), &format!("json_array({side}.content_head,{values})"));
    }
    witness = witness.replace("WHEN OLD.id IS NOT NEW.id", &format!("WHEN {changed} OR OLD.id IS NOT NEW.id"));
    if clear_state {
        witness = witness.replace("CASE WHEN OLD.ciphertext", "CASE WHEN OLD.local_purged IS NOT 1 AND NEW.local_purged=1 THEN 'purge' WHEN OLD.ciphertext");
    }
    db.execute_batch("DROP TRIGGER witness_source_insert_v1; DROP TRIGGER witness_source_update_v1; DROP TRIGGER witness_source_delete_v1;")?;
    db.execute_batch(&witness)?;
    Ok(())
}

/// purge helpers
impl LocalStore {
    /// Purge entry content: tombstone first, then clear ciphertext/body/vectors.
    pub fn purge_entry(&self, id: &str) -> Result<bool> {
        let id = id.trim_start_matches('#');
        self.write_transaction(|| {
            self.tombstone_exact(id)?;
            self.clear_entry_rows(id, true)
        })
    }

    pub(super) fn clear_entry_rows(&self, full_id: &str, explicit: bool) -> Result<bool> {
        self.connection
            .execute("DELETE FROM core_artifacts WHERE memory_id=?1", params![full_id])?;
        let kind = if self.plaintext { "context" } else { "" };
        let mut values = Self::content_clear_values(self.plaintext);
        if self.plaintext { values.push(("local_purged", "1")); }
        let clear = values.iter().map(|(column, value)| format!("{column}={value}")).collect::<Vec<_>>().join(",");
        let stamp = if explicit {
            Some(self.edit_stamp(full_id)?)
        } else if self.plaintext {
            // Only a pending clear emits a child operation. Local cleanup keeps the remote clock.
            let previous: Option<String> = self.connection.query_row(
                "SELECT updated_at FROM memories WHERE id=?1 AND dirty=1 AND local_purged IS NOT 1",
                [full_id], |row| row.get(0)).optional()?;
            previous.as_deref().map(|time| crate::transport::timestamp_after(Some(time))).transpose()?
        } else { None };
        let state = if explicit { ",deleted=1,kind=?3,recall_count=0,dirty=1" } else { "" };
        let sql = format!("UPDATE memories SET {clear}{state},updated_at=COALESCE(?2,updated_at) WHERE id=?1");
        let n = if explicit {
            self.connection.execute(&sql, params![full_id, stamp, kind])?
        } else {
            self.connection.execute(&sql, params![full_id, stamp])?
        };
        Ok(n > 0)
    }

    /// Clear local content fields (called on an empty tombstone — remote already purged, local syncs the clear).
    pub fn purge_content(&self, id: &str) -> Result<()> {
        self.write_transaction(|| {
            self.clear_entry_rows(id, false).map(|_| ())
        })
    }

    /// Clear tombstone content older than purge_days (auto-clean old tombstones).
    /// purge_days=0 → clear now; returns rows cleared.
    pub fn auto_purge_old(&self, days: i64) -> Result<usize> {
        let cutoff = (chrono::Utc::now() - chrono::Duration::days(days)).to_rfc3339();
        self.write_transaction(|| {
            let eligible = if self.plaintext {
                format!("local_purged=0 OR {}", Self::retained_content_predicate())
            } else {
                "ciphertext<>''".to_owned()
            };
            let mut statement = self.connection.prepare(&format!(
                "SELECT id FROM memories WHERE deleted=1 AND updated_at < ?1 AND ({eligible})"))?;
            let ids = statement.query_map([cutoff], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for id in &ids {
                self.clear_entry_rows(id, false)?;
            }
            Ok(ids.len())
        })
    }
}

impl MemoryTransport for LocalStore {
    fn put(&self, memory: &StoredMemory) -> Result<bool> {
        self.put_inner(memory, true)
    }

    fn all(&self, include_deleted: bool) -> Result<Vec<StoredMemory>> {
        let snapshot = self.connection.is_autocommit().then(|| self.connection.unchecked_transaction()).transpose()?;
        let mut out = self.catalog_rows(include_deleted)?;
        self.attach_retrieval_index(&mut out)?;
        if let Some(snapshot) = snapshot { snapshot.commit()?; }
        Ok(out)
    }

    fn max_updated_at(&self) -> Result<Option<String>> {
        let value: Option<String> = self
            .connection
            .query_row("SELECT MAX(updated_at) FROM memories", [], |row| row.get(0))
            .ok();
        Ok(value.filter(|s| !s.is_empty()))
    }

    fn forget(&self, id: &str) -> Result<bool> {
        // list/show print 🆔 with a # prefix; paste as-is — this entry strips #
        let id = id.trim_start_matches('#');
        let stamp = self.edit_stamp(id)?;
        // Prefix match: exact id first, else unique prefix (ambiguous → leave and report)
        let n = self.connection.execute(
            "UPDATE memories SET deleted = 1, updated_at = ?2, dirty = 1 WHERE id = ?1 AND deleted = 0",
            params![id, stamp],
        )?;
        if n > 0 {
            return Ok(true);
        }
        let mut hits: Vec<String> = Vec::new();
        {
            let mut stmt = self
                .connection
                .prepare("SELECT id FROM memories WHERE deleted = 0 AND id LIKE ?1 || '%'")?;
            let rows = stmt.query_map(params![id], |row| row.get::<_, String>(0))?;
            for r in rows {
                hits.push(r?);
            }
        }
        if hits.len() == 1 {
            let stamp = self.edit_stamp(&hits[0])?;
            let n = self.connection.execute(
                "UPDATE memories SET deleted = 1, updated_at = ?2, dirty = 1 WHERE id = ?1",
                params![hits[0], stamp],
            )?;
            return Ok(n > 0);
        }
        if hits.len() > 1 {
            eprintln!(
                "warning: prefix {} matches {} entries; use a longer id",
                id,
                hits.len()
            );
            return Ok(false);
        }
        Ok(false)
    }

    fn count(&self) -> Result<i64> {
        Ok(self.connection.query_row(
            "SELECT COUNT(*) FROM memories WHERE deleted = 0",
            [],
            |row| row.get(0),
        )?)
    }
}
