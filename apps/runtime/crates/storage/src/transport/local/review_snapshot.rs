//! One local read view for review candidates, their sources and the commit CAS.

use anyhow::{Context, Result};
use respire_protocol::MemoryEntry;
use std::collections::{HashMap, HashSet};

use super::{LocalStore, MemoryTransport};

#[derive(Debug, Clone)]
pub struct ReviewSnapshot {
    pub memory_revision: String,
    pub memories: Vec<crate::StoredMemory>,
    pub unavailable_ids: Vec<String>,
}

pub struct RecallDelta {
    pub revision: i64,
    pub memory_revision: String,
    pub rows: Vec<(crate::StoredMemory, Option<MemoryEntry>)>,
    pub removed: Vec<String>,
}

impl LocalStore {
    /// The owner predicate is applied before decoding any body. A changed ID
    /// outside the current scope removes a previously authorized record.
    pub fn authorized_recall_delta(
        &self,
        owner: &str,
        generation: &str,
        since: Option<i64>,
        heat: Option<&HashMap<String, i64>>,
    ) -> Result<RecallDelta> {
        let tx = self.connection.unchecked_transaction()?;
        let mut delta = RecallDelta {
            revision: self.retrieval_revision()?,
            memory_revision: self.memory_revision()?,
            rows: Vec::new(),
            removed: Vec::new(),
        };
        if since == Some(delta.revision) && heat.is_none() {
            tx.commit()?;
            return Ok(delta);
        }
        let fields = super::structured_record::FIELDS;
        let sql = format!("SELECT {fields},recall_count FROM memories WHERE user=?1");
        let mut read = |row: &rusqlite::Row<'_>| -> Result<()> {
            if row.get::<_, bool>("deleted")? {
                let memory = self
                    .memory_exact(row.get_ref("id")?.as_str()?)?
                    .context("missing tombstone")?;
                delta.rows.push((memory, None));
            } else {
                let (memory, entry) = self.resident_entry(row, generation)?;
                delta.rows.push((memory, Some(entry)));
            }
            Ok(())
        };
        if let Some(since) = since {
            let mut ids = tx.prepare_cached(super::resident::CHANGED_IDS)?;
            let mut changes = ids
                .query_map([since], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<std::collections::HashSet<_>>>()?;
            // Heat is deliberately outside the content revision. Only an
            // explicit read_heat request needs this narrow counter projection.
            if let Some(heat) = heat {
                let mut counts = tx.prepare_cached(
                    "SELECT id,recall_count FROM memories WHERE user=?1 AND deleted=0",
                )?;
                let mut rows = counts.query([owner])?;
                while let Some(row) = rows.next()? {
                    let id = row.get_ref(0)?.as_str()?;
                    if heat.get(id) != Some(&row.get::<_, i64>(1)?) {
                        changes.insert(id.to_owned());
                    }
                }
            }
            let mut exact = tx.prepare_cached(&format!("{sql} AND id=?2"))?;
            for id in changes {
                let mut rows = exact.query([owner, &id])?;
                if let Some(row) = rows.next()? {
                    read(row)?;
                } else {
                    delta.removed.push(id);
                }
            }
        } else {
            let mut all = tx.prepare(&sql)?;
            let mut rows = all.query([owner])?;
            while let Some(row) = rows.next()? {
                read(row)?;
            }
        }
        tx.commit()?;
        Ok(delta)
    }

    /// Remote head availability can change independently of retrieval inputs.
    pub fn recall_unavailable_ids(&self, revision: &str) -> Result<Vec<String>> {
        let tx = self.connection.unchecked_transaction()?;
        anyhow::ensure!(
            self.memory_revision()? == revision,
            super::MemorySourceChanged
        );
        let ids = self.unavailable_ids()?;
        tx.commit()?;
        Ok(ids)
    }

    /// Includes tombstones so Core can distinguish a deleted source from a live one.
    pub fn review_snapshot(&self) -> Result<ReviewSnapshot> {
        let transaction = self.connection.unchecked_transaction()?;
        let snapshot = self.review_snapshot_inner()?;
        transaction.commit()?;
        Ok(snapshot)
    }

    /// Read authorized bodies and their CAS revision in the same SQLite snapshot.
    pub fn structured_review_snapshot(
        &self,
        owner: &str,
    ) -> Result<(ReviewSnapshot, HashMap<String, MemoryEntry>)> {
        let transaction = self.connection.unchecked_transaction()?;
        let mut snapshot = self.review_snapshot_inner()?;
        snapshot.memories.retain(|row| row.user == owner);
        let authorized: HashSet<_> = snapshot.memories.iter().map(|row| row.id.as_str()).collect();
        snapshot
            .unavailable_ids
            .retain(|id| authorized.contains(id.as_str()));
        let mut entries = HashMap::with_capacity(snapshot.memories.len());
        for row in &snapshot.memories {
            if !row.deleted {
                let record = self
                    .read_record(&row.id)?
                    .context("missing live review record")?;
                let entry = record
                    .payload
                    .into_entry(record.id)
                    .map_err(anyhow::Error::msg)?;
                entries.insert(row.id.clone(), entry);
            }
        }
        transaction.commit()?;
        Ok((snapshot, entries))
    }

    fn review_snapshot_inner(&self) -> Result<ReviewSnapshot> {
        let memory_revision = self.memory_revision()?;
        let memories = self.all(true)?;
        let unavailable_ids = self.unavailable_ids()?;
        Ok(ReviewSnapshot {
            memory_revision,
            memories,
            unavailable_ids,
        })
    }

    fn unavailable_ids(&self) -> Result<Vec<String>> {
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
        Ok(unavailable_ids)
    }
}
