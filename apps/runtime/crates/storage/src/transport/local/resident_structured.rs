//! Test-only scoped SQL materialization; artifacts here are derived fixture bytes.
use super::*;
use super::super::structured_record;
use respire_protocol::MemoryEntry;

pub(super) const CHANGED_IDS: &str = "SELECT memory_id FROM retrieval_changes
    INDEXED BY retrieval_changes_by_revision WHERE revision>?1";

#[path = "resident_structured_tests.rs"]
mod tests;

impl LocalStore {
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

}
