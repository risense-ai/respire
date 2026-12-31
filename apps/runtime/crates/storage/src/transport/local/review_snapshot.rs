//! One local read view for review candidates, their sources and the commit CAS.

use anyhow::Result;

use super::{catalog, LocalStore};

#[derive(Debug, Clone)]
pub struct ReviewSnapshot {
    pub memory_revision: String,
    pub memories: Vec<crate::StoredMemory>,
    pub unavailable_ids: Vec<String>,
}

impl LocalStore {
    pub fn owner_catalog(&self, owner: &str, include_deleted: bool) -> Result<Vec<crate::StoredMemory>> {
        let filter = if include_deleted { "" } else { " AND deleted=0 ORDER BY id" };
        let mut statement = self.connection.prepare(&format!("{} WHERE user=?1{filter}", catalog::MEMORY_SELECT))?;
        let rows = statement.query_map([owner], Self::row_to_memory)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Select the owner's rows before reading live bodies in the same transaction.
    pub fn recall_snapshot(&self, owner: &str) -> Result<(ReviewSnapshot, Vec<super::LocalEntry>)> {
        let transaction = self.connection.unchecked_transaction()?;
        let memory_revision = self.memory_revision()?;
        let mut memories = self.owner_catalog(owner, true)?;
        self.attach_retrieval_index(&mut memories)?;
        let entries = self.live_bodies(memories.iter().filter(|row| !row.deleted))?;
        let unavailable_ids = {
            let mut statement = self.connection.prepare(
                "SELECT h.id FROM sync_remote_heads h LEFT JOIN sync_base b ON b.id=h.id
                 WHERE h.decode_error<>'' OR (
                   (b.rev IS NULL OR b.rev<h.rev) AND
                   CASE WHEN h.wire='' OR NOT json_valid(h.wire) THEN 1 ELSE NOT EXISTS(
                     SELECT 1 FROM memories m WHERE m.id=h.id
                       AND m.user IS json_extract(h.wire,'$.user')
                       AND m.ciphertext IS json_extract(h.wire,'$.ciphertext')
                       AND m.nonce IS json_extract(h.wire,'$.nonce')
                       AND m.updated_at IS json_extract(h.wire,'$.updated_at')
                       AND m.deleted IS json_extract(h.wire,'$.deleted')
                   ) END
                 ) ORDER BY h.id",
            )?;
            let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        transaction.commit()?;
        Ok((ReviewSnapshot { memory_revision, memories, unavailable_ids }, entries))
    }
}
