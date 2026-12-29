use super::LocalStore;
use anyhow::{Context, Result};
use rusqlite::{params, OptionalExtension};

pub(super) const CHANGE_INDEX: &str = "CREATE INDEX IF NOT EXISTS retrieval_changes_revision ON retrieval_changes(revision,memory_id)";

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

impl LocalStore {
    pub fn library_identity(&self) -> Result<&str> {
        self.connection.path().context("resident retrieval requires a persistent library")
    }

    pub fn retrieval_revision(&self) -> Result<i64> {
        Ok(self.connection.query_row("SELECT revision FROM retrieval_revision WHERE singleton=1", [], |row| row.get(0))?)
    }

    /// The revision, source rows and artifacts come from one WAL read snapshot.
    pub fn retrieval_delta(&self, since: Option<i64>) -> Result<(i64, Vec<super::LocalRecord>, Vec<String>)> {
        let tx = self.connection.unchecked_transaction()?;
        let revision = self.retrieval_revision()?;
        let Some(since) = since else {
            let all = self.entry_records(false)?;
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
            if let Some(mut record) = self.entry_record(&id)?.filter(|record| !record.memory.deleted) {
                record.memory.local_artifact = self.connection.query_row(
                    "SELECT artifact FROM core_artifacts WHERE memory_id=?1 AND model=?2 AND source=?3",
                    params![id,generation,record.version.to_string()], |row| row.get(0)).optional()?.unwrap_or_default();
                changed.push(record);
            } else { removed.push(id); }
        }
        tx.commit()?;
        Ok((revision, changed, removed))
    }
}
