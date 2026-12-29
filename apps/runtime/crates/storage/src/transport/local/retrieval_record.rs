use super::*;

// Bind only derived features to the exact Core input, including the full tail.
// Stream into the digest so no second body buffer or wire record is created.
pub(in crate::transport::local) fn record_source(entry: &respire_protocol::MemoryEntry) -> Result<String> {
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    serde_json::to_writer(&mut digest, entry)?;
    Ok(format!("entry-v1:{:x}", digest.finalize()))
}

impl LocalStore {
    pub(in crate::transport::local) fn record_artifact(
        &self,
        entry: &respire_protocol::MemoryEntry,
        generation: &str,
    ) -> Result<Vec<u8>> {
        Ok(self.connection.query_row(
            "SELECT artifact FROM core_artifacts WHERE memory_id=?1 AND model=?2 AND source=?3",
            params![entry.id,generation,record_source(entry)?], |row| row.get(0),
        ).optional()?.unwrap_or_default())
    }
}
