use super::*;
use respire_protocol::MemoryEntry;

#[cfg(test)]
#[path = "plaintext_tests.rs"]
mod plaintext_tests;

/// A local read carries its exact CAS version beside the existing business and wire types.
/// It has no wire serialization.
#[derive(Debug, Clone)]
pub struct LocalRecord {
    pub entry: MemoryEntry,
    pub version: i64,
    pub memory: StoredMemory,
}

pub(super) fn record_select() -> String {
    format!("SELECT {},extras,local_version,user,updated_at,deleted,recall_count FROM memories m",
        catalog::entry_json("m"))
}

pub(super) fn read_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<LocalRecord> {
    let known: String = row.get(0)?;
    let extras: String = row.get(1)?;
    let entry = decode_entry(&known, &extras).map_err(|error|
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, error.into()))?;
    let owner: String = row.get(3)?;
    let stamp: String = row.get(4)?;
    let mut memory = LocalStore::entry_projection(&entry, &owner, &stamp, row.get(5)?)
        .map_err(|error| rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, error.into()))?;
    memory.local_recall_count = row.get(6)?;
    Ok(LocalRecord { entry, version: row.get(2)?, memory })
}

impl LocalStore {
    pub fn put_diary_entry(&self, entry: &MemoryEntry, previous: &LocalRecord,
        duplicates: &[&LocalRecord], artifact: &[u8]) -> Result<i64> {
        anyhow::ensure!(!previous.memory.deleted && previous.entry.id == entry.id, MemorySourceChanged);
        self.write_transaction(|| {
            for duplicate in duplicates {
                let current: Option<i64> = self.connection.query_row(
                    "SELECT local_version FROM memories WHERE id=?1 AND deleted=0",
                    [&duplicate.entry.id], |row| row.get(0)).optional()?;
                if current != Some(duplicate.version) { return Err(MemorySourceChanged.into()); }
            }
            let version = self.put_entry(entry, &previous.memory.user, &entry.updated_at,
                false, Some(previous.version), artifact)?;
            for duplicate in duplicates { self.forget(&duplicate.entry.id)?; }
            Ok(version)
        })
    }

    pub fn source_refs(&self, id: &str) -> Result<Option<Vec<respire_protocol::metadata::SourceRef>>> {
        let refs: Option<String> = self.connection.prepare_cached(
            "SELECT source_refs FROM memories WHERE id=?1 AND deleted=0")?
            .query_row([id], |row| row.get(0)).optional()?;
        refs.map(|refs| serde_json::from_str(&refs).map_err(Into::into)).transpose()
    }

    pub fn entry_record(&self, id: &str) -> Result<Option<LocalRecord>> {
        Ok(self.connection.prepare_cached(&format!("{} WHERE id=?1", record_select()))?
            .query_row([id], read_record).optional()?)
    }

    /// Read only the selected live bodies, using the existing primary-key index.
    pub fn active_entry_records<'a>(&self, ids: impl IntoIterator<Item = &'a str>) -> Result<Vec<LocalRecord>> {
        let mut records = Vec::new();
        self.visit_active_entry_records(ids, |record| { records.push(record?); Ok(()) })?;
        Ok(records)
    }

    /// Share export handles body conversion failures; strict readers retain every error.
    pub fn visit_active_entry_records<'a>(&self, ids: impl IntoIterator<Item = &'a str>,
        mut visit: impl FnMut(rusqlite::Result<LocalRecord>) -> Result<()>) -> Result<()> {
        let ids = serde_json::to_string(&ids.into_iter().collect::<Vec<_>>())?;
        let mut statement = self.connection.prepare(&format!(
            "{} WHERE deleted=0 AND id IN (SELECT value FROM json_each(?1))", record_select()))?;
        for record in statement.query_map([ids], read_record)? { visit(record)?; }
        Ok(())
    }

    pub fn entry_record_at(&self, id: &str, version: i64) -> Result<Option<LocalRecord>> {
        Ok(self.connection.prepare_cached(&format!("{} WHERE id=?1 AND local_version=?2", record_select()))?
            .query_row(params![id, version], read_record).optional()?)
    }

    pub fn diary_versions(&self) -> Result<Vec<(String, i64)>> {
        let mut statement = self.connection.prepare("SELECT id,local_version FROM memories WHERE deleted=0 AND importance='trivial'")?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn entry_records(&self, include_deleted: bool) -> Result<Vec<LocalRecord>> {
        let transaction = self.connection.is_autocommit().then(|| self.connection.unchecked_transaction()).transpose()?;
        let mut statement = self.connection.prepare(&format!("{}{}", record_select(),
            if include_deleted { "" } else { " WHERE deleted=0" }))?;
        let mut records = statement.query_map([], read_record)?.collect::<rusqlite::Result<Vec<_>>>()?;
        let positions: HashMap<_,_> = records.iter().enumerate()
            .map(|(index, record)| (record.entry.id.clone(), (index, record.version.to_string()))).collect();
        self.visit_retrieval_index(|id, source, artifact| {
            if let Some((index, _)) = positions.get(id).filter(|(_, version)| version == source) {
                records[*index].memory.local_artifact = artifact.to_vec();
            }
        })?;
        if let Some(transaction) = transaction { transaction.commit()?; }
        Ok(records)
    }

    /// Preserve catalog validation, source-matched artifacts and input order;
    /// decode only the bodies selected by the existing business policy.
    pub fn candidate_entry_records(&self,
        select: fn(&[StoredMemory]) -> Vec<StoredMemory>) -> Result<Vec<LocalRecord>> {
        let transaction = self.connection.is_autocommit().then(|| self.connection.unchecked_transaction()).transpose()?;
        let selected = select(&self.all(false)?);
        let mut bodies: HashMap<_, _> = self.active_entry_records(selected.iter().map(|row| row.id.as_str()))?
            .into_iter().map(|record| (record.entry.id.clone(), record)).collect();
        let records = selected.into_iter().map(|memory| -> Result<LocalRecord> {
            let mut record = bodies.remove(&memory.id).context("selected candidate disappeared")?;
            record.memory.local_artifact = memory.local_artifact;
            Ok(record)
        }).collect::<Result<Vec<_>>>()?;
        if let Some(transaction) = transaction { transaction.commit()?; }
        Ok(records)
    }

    fn content_clear_values(&self) -> Vec<(&'static str, &'static str)> {
        let mut values = vec![("ciphertext", "''"), ("nonce", "''"), ("embedding_enc", "''"),
            ("embedding", "NULL"), ("title", "''"), ("content_head", "''"),
            ("tags", if self.plaintext { "'[]'" } else { "''" }), ("project", "''"), ("computer", "''")];
        if self.plaintext {
            values.extend([("content", "''"), ("emotion", "-1"), ("supersedes", "''"),
                ("superseded_by", "''"), ("see_also", "'[]'"), ("extras", "'{}'"),
                ("payload_user", "''"), ("payload_updated_at", "''")]);
        }
        values
    }

    /// Save one complete local version through the same row/chunk transaction.
    /// None requires a new ID; otherwise the exact prior version must still exist.
    pub fn put_entry(&self, entry: &MemoryEntry, owner: &str, sync_stamp: &str,
        deleted: bool, expected_version: Option<i64>, artifact: &[u8]) -> Result<i64> {
        self.write_transaction(|| {
        let current: Option<i64> = self.connection.query_row(
            "SELECT local_version FROM memories WHERE id=?1", [&entry.id], |row| row.get(0)).optional()?;
        if current != expected_version { return Err(MemorySourceChanged.into()); }
        let mut memory = Self::entry_projection(entry, owner, sync_stamp, deleted)?;
        memory.local_artifact = artifact.to_vec();
        self.put_record_policy(&memory, true, true, Some(entry))?;
        let version = self.connection.query_row("SELECT local_version FROM memories WHERE id=?1",
            [&entry.id], |row| row.get(0))?;
        Ok(version)
        })
    }

    pub(super) fn entry_projection(entry: &MemoryEntry, owner: &str, sync_stamp: &str,
        deleted: bool) -> Result<StoredMemory> {
        let mut memory = StoredMemory::new_pending(entry.id.clone(), owner.to_owned());
        memory.updated_at = sync_stamp.to_owned();
        memory.deleted = deleted;
        memory.local_kind = entry.kind.as_str().to_owned();
        memory.local_tags = entry.tags.join(",");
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

    pub fn entry(&self, id: &str) -> Result<Option<(MemoryEntry, i64)>> {
        Ok(self.entry_record(id)?.map(|record| (record.entry, record.version)))
    }
}

pub(super) fn decode_entry(known: &str, extras: &str) -> Result<MemoryEntry> {
    let mut entry: MemoryEntry = serde_json::from_str(known)?;
    entry.unknown_fields = serde_json::from_str(extras)?;
    Ok(entry)
}

pub(super) fn validate_plaintext_schema(db: &Connection) -> Result<()> {
    db.prepare(&format!("SELECT {},extras,local_version FROM memories m LIMIT 0", catalog::entry_json("m")))?;
    db.prepare("SELECT local_version,entry,extras FROM sync_outbox LIMIT 0")?;
    anyhow::ensure!(!startup_schema::requires_repair(db)?, "plaintext library schema requires verified restore");
    let reference = Connection::open_in_memory()?;
    witness::register_witness_functions(&reference)?;
    startup_schema::all_steps(&reference)?;
    install_plaintext_schema(&reference)?;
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

pub(super) fn entry_changed(old: &str, new: &str) -> String {
    ["user", "updated_at", "deleted", "kind", "tags", "title", "project", "computer",
        "created_at", "parent_id", "importance", "device", "modified_by", "memory_contract",
        "summary", "source_refs", "valid_until", "review_at", "artifact", "verification",
        "content", "emotion", "supersedes", "superseded_by", "see_also", "extras", "payload_user", "payload_updated_at"]
        .iter().map(|column| format!("{old}.{column} IS NOT {new}.{column}")).collect::<Vec<_>>().join(" OR ")
}

pub(super) fn install_plaintext_schema(db: &Connection) -> Result<()> {
    add_plaintext_columns(db)?;
    install_plaintext_triggers(db)
}

pub(super) fn add_plaintext_columns(db: &Connection) -> Result<()> {
    db.execute_batch(super::resident::CHANGE_INDEX)?;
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

pub(super) fn install_plaintext_triggers(db: &Connection) -> Result<()> {
    db.execute_batch("
        DROP TRIGGER sync_capture_insert; DROP TRIGGER sync_capture_update;
        DROP TRIGGER memory_revision_update;")?;
    let changed = entry_changed("OLD", "NEW");
    let snapshot = catalog::entry_json("NEW");
    for (name, event, condition, version) in [
        ("insert", "INSERT", "NEW.dirty=1".to_owned(), "NEW.local_version"),
        ("update", "UPDATE", format!("NEW.dirty=1 AND ({changed})"),
            "CASE WHEN NEW.local_version=OLD.local_version THEN OLD.local_version+1 ELSE NEW.local_version END"),
    ] {
        db.execute_batch(&format!("CREATE TRIGGER sync_capture_{name} AFTER {event} ON memories WHEN {condition}
            BEGIN INSERT INTO sync_outbox(op_id,id,base_rev,parent_op_id,user,ciphertext,nonce,updated_at,deleted,local_version,entry,extras)
            VALUES(lower(hex(randomblob(16))),NEW.id,(SELECT rev FROM sync_base WHERE id=NEW.id),
                (SELECT op_id FROM sync_outbox WHERE id=NEW.id AND state='pending' ORDER BY seq DESC LIMIT 1),
                NEW.user,'','',NEW.updated_at,NEW.deleted,{version},{snapshot},NEW.extras); END;"))?;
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
    db.execute_batch("DROP TRIGGER witness_source_insert_v1; DROP TRIGGER witness_source_update_v1; DROP TRIGGER witness_source_delete_v1;")?;
    db.execute_batch(&witness)?;
    Ok(())
}

/// purge helpers
impl LocalStore {
    /// Purge entry content: tombstone first, then clear ciphertext/body/vectors.
    pub fn purge_entry(&self, id: &str) -> Result<bool> {
        let id = id.trim_start_matches('#');
        let stamp = chrono::Utc::now().to_rfc3339();
        self.write_transaction(|| {
            self.forget(id)?;
            self.clear_entry_rows(id, Some(&stamp), false)
        })
    }

    pub(super) fn clear_entry_rows(&self, full_id: &str, stamp: Option<&str>, set_deleted: bool) -> Result<bool> {
        self.connection
            .execute("DELETE FROM core_artifacts WHERE memory_id=?1", params![full_id])?;
        let kind = if self.plaintext { "context" } else { "" };
        let clear = self.content_clear_values().iter().map(|(column, value)| format!("{column}={value}")).collect::<Vec<_>>().join(",");
        let state = if stamp.is_some() { ",deleted=CASE WHEN ?3 THEN 1 ELSE deleted END,kind=?4,recall_count=0,dirty=1,updated_at=?2" } else { "" };
        let sql = format!("UPDATE memories SET {clear}{state} WHERE id=?1");
        let n = match stamp {
            Some(stamp) => self.connection.execute(&sql, params![full_id, stamp, set_deleted, kind])?,
            None => self.connection.execute(&sql, [full_id])?,
        };
        Ok(n > 0)
    }

    /// Clear local content fields (called on an empty tombstone — remote already purged, local syncs the clear).
    pub fn purge_content(&self, id: &str) -> Result<()> {
        self.write_transaction(|| {
            self.clear_entry_rows(id, None, false).map(|_| ())
        })
    }

    /// Clear tombstone content older than purge_days (auto-clean old tombstones).
    /// purge_days=0 → clear now; returns rows cleared.
    pub fn auto_purge_old(&self, days: i64) -> Result<usize> {
        let cutoff = (chrono::Utc::now() - chrono::Duration::days(days)).to_rfc3339();
        self.write_transaction(|| {
        let eligible = if self.plaintext {
            self.content_clear_values().iter().map(|(column, value)| format!("{column} IS NOT {value}")).collect::<Vec<_>>().join(" OR ")
        } else { "ciphertext<>''".to_owned() };
        let ids: Vec<String> = {
            let mut stmt = self.connection.prepare(
                &format!("SELECT id FROM memories WHERE deleted=1 AND updated_at < ?1 AND ({eligible})"),
            )?;
            let rows = stmt.query_map(params![cutoff], |row| row.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        for id in &ids {
            self.clear_entry_rows(id, None, false)?;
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
        let tx = self.connection.is_autocommit().then(|| self.connection.unchecked_transaction()).transpose()?;
        let mut statement = self.catalog_statement(include_deleted)?;
        let rows = statement.query_map([], |row| Self::row_to_memory(row, self.plaintext))?;
        let mut out = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        self.attach_retrieval_index(&mut out)?;
        if let Some(tx) = tx { tx.commit()?; }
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
