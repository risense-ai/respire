use super::{structured_record, LocalStore};
use respire_protocol::MemoryEntry;
use crate::{StoredMemory, transport::MemoryTransport};
use anyhow::{Context, Result};
use rusqlite::{params, OptionalExtension};

#[cfg(test)]
#[path = "resident_tests.rs"]
mod tests;

#[derive(Debug)]
pub struct MemorySourceChanged;
impl std::fmt::Display for MemorySourceChanged {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("memory changed during preparation; retry from the latest version")
    }
}
impl std::error::Error for MemorySourceChanged {}

// Fail closed if Preview setup omitted the range index.
pub(super) const CHANGED_IDS: &str = "SELECT memory_id FROM retrieval_changes
    INDEXED BY retrieval_changes_by_revision WHERE revision>?1";

impl LocalStore {
    /// Install alongside the structured columns during guarded Preview setup.
    /// The legacy startup catalog must not require this index on v1 libraries.
    pub const RESIDENT_INDEX_SQL: &'static str =
        "CREATE INDEX IF NOT EXISTS retrieval_changes_by_revision ON retrieval_changes(revision,memory_id);
         CREATE TRIGGER IF NOT EXISTS invalidate_record_artifacts AFTER UPDATE OF
             id,user,updated_at,deleted,kind,tags,title,project,computer,created_at,parent_id,
             importance,device,modified_by,content,payload_user,payload_updated_at,emotion,
             supersedes,see_also,extensions,memory_contract,summary,source_refs,valid_until,
             review_at,artifact,verification,superseded_by ON memories
         WHEN (OLD.id, OLD.user, OLD.updated_at, OLD.deleted, OLD.kind,
               OLD.tags, OLD.title, OLD.project, OLD.computer, OLD.created_at,
               OLD.parent_id, OLD.importance, OLD.device, OLD.modified_by, OLD.content,
               OLD.payload_user, OLD.payload_updated_at, OLD.emotion, OLD.supersedes, OLD.see_also,
               OLD.extensions, OLD.memory_contract, OLD.summary, OLD.source_refs, OLD.valid_until,
               OLD.review_at, OLD.artifact, OLD.verification, OLD.superseded_by)
           IS NOT (NEW.id, NEW.user, NEW.updated_at, NEW.deleted, NEW.kind,
               NEW.tags, NEW.title, NEW.project, NEW.computer, NEW.created_at,
               NEW.parent_id, NEW.importance, NEW.device, NEW.modified_by, NEW.content,
               NEW.payload_user, NEW.payload_updated_at, NEW.emotion, NEW.supersedes, NEW.see_also,
               NEW.extensions, NEW.memory_contract, NEW.summary, NEW.source_refs, NEW.valid_until,
               NEW.review_at, NEW.artifact, NEW.verification, NEW.superseded_by) BEGIN
             DELETE FROM core_artifacts WHERE memory_id=OLD.id AND source GLOB 'entry-v1:*';
         END;
         CREATE TRIGGER IF NOT EXISTS remove_record_artifacts AFTER DELETE ON memories BEGIN
             DELETE FROM core_artifacts WHERE memory_id=OLD.id AND source GLOB 'entry-v1:*';
         END;";

    /// Acquire SQLite's writer only for source validation and durable commit.
    pub fn put_checked(&self, memory: &StoredMemory, expected_source: Option<&str>) -> Result<bool> {
        let tx = rusqlite::Transaction::new_unchecked(&self.connection, rusqlite::TransactionBehavior::Immediate)?;
        let written = self.put_checked_inner(memory, expected_source)?;
        tx.commit()?;
        Ok(written)
    }

    fn put_checked_inner(&self, memory: &StoredMemory, expected_source: Option<&str>) -> Result<bool> {
        let current = self.connection.query_row("SELECT ciphertext,deleted FROM memories WHERE id=?1",
            [&memory.id], |row| Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?))).optional()?;
        let matches = match (expected_source, current.as_ref()) {
            (Some(expected), Some((current, false))) => expected == current,
            (None, None | Some((_, true))) => true,
            _ => false,
        };
        if !matches { return Err(MemorySourceChanged.into()); }
        self.put_inner(memory, true)
    }
    pub fn put_diary_checked(&self, memory: &StoredMemory, expected_source: &str,
        duplicates: &[&StoredMemory]) -> Result<bool> {
        let tx = rusqlite::Transaction::new_unchecked(&self.connection, rusqlite::TransactionBehavior::Immediate)?;
        for duplicate in duplicates {
            let unchanged: bool = self.connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM memories WHERE id=?1 AND ciphertext=?2 AND deleted=0)",
                params![duplicate.id, duplicate.ciphertext], |row| row.get(0))?;
            if !unchanged { return Err(MemorySourceChanged.into()); }
        }
        let written = self.put_checked_inner(memory, Some(expected_source))?;
        if written { for duplicate in duplicates { self.forget(&duplicate.id)?; } }
        tx.commit()?;
        Ok(written)
    }

    pub fn library_identity(&self) -> Result<&str> {
        self.connection.path().context("resident retrieval requires a persistent library")
    }

    /// A different library may replace a closed database at the same path.
    pub fn resident_library_id(&self) -> Result<String> {
        Ok(self.connection.query_row(
            "SELECT value FROM meta WHERE key='witness_library_id_v1' AND value<>''",
            [], |row| row.get(0),
        )?)
    }

    pub fn retrieval_revision(&self) -> Result<i64> {
        Ok(self.connection.query_row("SELECT revision FROM retrieval_revision WHERE singleton=1", [], |row| row.get(0))?)
    }

    /// Read one WAL snapshot. Only a cold start enumerates the active library.
    pub fn resident_delta(
        &self,
        since: Option<i64>,
        generation: &str,
    ) -> Result<(i64, Vec<(StoredMemory, MemoryEntry)>, Vec<String>)> {
        let tx = self.connection.unchecked_transaction()?;
        let revision = self.retrieval_revision()?;
        let mut changed = Vec::new();
        let mut removed = Vec::new();
        {
            let fields = structured_record::FIELDS;
            let sql = format!("SELECT {fields}, recall_count FROM memories WHERE deleted=0");
            if let Some(since) = since {
                let mut ids = tx.prepare_cached(CHANGED_IDS)?;
                let mut exact = tx.prepare_cached(&format!("{sql} AND id=?1"))?;
                let mut rows = ids.query([since])?;
                while let Some(change) = rows.next()? {
                    let id = change.get_ref(0)?.as_str()?;
                    let mut source = exact.query([id])?;
                    match source.next()? {
                        Some(row) => changed.push(self.resident_entry(row, generation)?),
                        None => removed.push(id.to_owned()),
                    }
                }
            } else {
                let mut all = tx.prepare(&sql)?;
                let mut rows = all.query([])?;
                while let Some(row) = rows.next()? {
                    changed.push(self.resident_entry(row, generation)?);
                }
            }
        }
        tx.commit()?;
        Ok((revision, changed, removed))
    }

    pub(super) fn resident_entry(&self, row: &rusqlite::Row<'_>, generation: &str) -> Result<(StoredMemory, MemoryEntry)> {
        let record = structured_record::decode(row)?.context("missing active resident body")?;
        let payload = &record.payload;
        let mut memory = StoredMemory::new_pending(record.id.clone(), record.user);
        memory.updated_at = record.updated_at;
        memory.local_recall_count = row.get("recall_count")?;
        memory.local_kind = payload.kind.clone();
        memory.local_tags = payload.tags.clone();
        memory.local_title = payload.title.clone();
        memory.local_project = payload.project.clone();
        memory.local_computer = payload.computer.clone();
        memory.local_parent_id = payload.parent_id.clone();
        memory.local_created_at = payload.created_at.clone();
        memory.local_importance = payload.importance.clone();
        memory.local_device = payload.device.clone();
        memory.local_modified_by = payload.modified_by.clone();
        memory.local_meta = payload.metadata.clone();
        memory.local_content_head = payload.content.chars().take(500).collect();
        let entry = record.payload.into_entry(record.id).map_err(anyhow::Error::msg)?;
        memory.local_artifact = self.record_artifact(&entry, generation)?;
        Ok((memory, entry))
    }

    /// The revision, source rows and artifacts come from one WAL read snapshot.
    pub fn retrieval_delta(&self, since: Option<i64>) -> Result<(i64, Vec<StoredMemory>, Vec<String>)> {
        if self.has_structured_records()? {
            let (revision, rows, removed) = self.resident_delta(since, &self.active_generation_key()?)?;
            return Ok((revision, rows.into_iter().map(|(memory, _)| memory).collect(), removed));
        }
        let tx = self.connection.unchecked_transaction()?;
        let revision = self.retrieval_revision()?;
        let Some(since) = since else {
            let all = self.all(false)?;
            tx.commit()?;
            return Ok((revision, all, Vec::new()));
        };
        let ids = self.connection.prepare("SELECT memory_id FROM retrieval_changes WHERE revision>?1")?
            .query_map([since], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let generation = self.active_generation_key()?;
        let mut changed = Vec::new();
        let mut removed = Vec::new();
        for id in ids {
            let memory = self.connection.query_row(
                "SELECT id,user,ciphertext,nonce,embedding_enc,updated_at,deleted,
                 kind,tags,title,project,computer,embedding,created_at,parent_id,content_head,recall_count,importance,device,modified_by,
                 memory_contract,summary,source_refs,valid_until,review_at,COALESCE(artifact,'null'),COALESCE(verification,'null')
                 FROM memories WHERE id=?1 AND deleted=0", [&id], Self::row_to_memory).optional()?;
            if let Some(mut memory) = memory {
                memory.local_artifact = self.connection.query_row(
                    "SELECT artifact FROM core_artifacts WHERE memory_id=?1 AND model=?2 AND source=?3",
                    params![memory.id,generation,memory.ciphertext], |row| row.get(0)).optional()?.unwrap_or_default();
                changed.push(memory);
            } else { removed.push(id); }
        }
        tx.commit()?;
        Ok((revision, changed, removed))
    }
}
