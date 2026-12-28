use super::*;
use crate::MemoryEngine;

impl LocalStore {
    pub(super) fn require_legacy(&self) -> Result<()> {
        if self
            .connection
            .prepare_cached("SELECT 1 FROM meta WHERE key='sync_v2_epoch'")?
            .exists([])?
        {
            bail!("V1 response after V2 negotiation");
        }
        Ok(())
    }

    fn needs_winner(&self) -> Result<bool> {
        Ok(self
            .connection
            .prepare_cached("SELECT 1 FROM meta WHERE key GLOB 'sync_v1_refetch:*'")?
            .exists([])?)
    }

    fn legacy_cursor(&self) -> Result<Option<u64>> {
        let cursor: Option<String> = self
            .connection
            .query_row(
                "SELECT value FROM meta WHERE key='sync_cursor'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        Ok(cursor.map(|value| value.parse()).transpose()?)
    }

    pub fn legacy_fetch_cursor(&self) -> Result<Option<u64>> {
        self.require_legacy()?;
        if self.needs_winner()? {
            return Ok(None);
        }
        self.legacy_cursor()
    }

    /// The server has no operation IDs. Only an exact wire echo can confirm a
    /// pending attempt after a lost reply. A timestamp tie alone proves nothing.
    fn reconcile_echo(tx: &Transaction<'_>, blob: &StoredMemory) -> Result<()> {
        let pending: Option<String> = tx
            .prepare_cached(
                "SELECT op_id FROM sync_outbox WHERE id=?1 AND state='pending'
             AND updated_at=?2 AND deleted=?3 AND nonce=?4 AND ciphertext=?5
             ORDER BY seq LIMIT 1",
            )?
            .query_row(
                params![
                    blob.id,
                    blob.updated_at,
                    blob.deleted,
                    blob.nonce,
                    blob.ciphertext
                ],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(op_id) = pending {
            Self::retire_pending(tx, &op_id, &blob.id, "legacy")?;
        }
        Ok(())
    }

    /// Decode even a losing row. Any invalid item rolls back the entire fetch,
    /// including inferred deliveries, pending refetches and the previous cursor.
    pub fn apply_legacy(
        &self,
        keys: &SessionKeys,
        blobs: Vec<StoredMemory>,
        cursor: u64,
    ) -> Result<usize> {
        let tx = Transaction::new_unchecked(&self.connection, TransactionBehavior::Immediate)?;
        self.require_legacy()?;
        if self
            .legacy_cursor()?
            .is_some_and(|previous| cursor < previous)
        {
            bail!("V1 cursor moved backwards");
        }
        let structured = self.has_structured_records()?;
        let refetch = self.needs_winner()?;
        let mut changed = 0;
        for mut blob in blobs {
            anyhow::ensure!(!blob.id.is_empty(), "missing V1 object id");
            let empty = blob.deleted && blob.ciphertext.is_empty();
            anyhow::ensure!(
                !empty || blob.nonce.is_empty(),
                "incomplete tombstone envelope"
            );
            Self::reconcile_echo(&tx, &blob)?;
            if refetch {
                tx.execute(
                    "DELETE FROM meta WHERE key=?1",
                    [format!("sync_v1_refetch:{}", blob.id)],
                )?;
            }
            if structured {
                let record = if empty {
                    None
                } else {
                    Some(MemoryEngine::open_record(keys, &blob)?)
                };
                let current = tx
                    .query_row(
                        "SELECT updated_at,dirty FROM memories WHERE id=?1",
                        [&blob.id],
                        |row| Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?)),
                    )
                    .optional()?;
                if let Some((stamp, dirty)) = current {
                    if dirty
                        || crate::transport::compare_timestamps(&stamp, &blob.updated_at)?.is_gt()
                    {
                        continue;
                    }
                }
                if let Some(record) = record {
                    self.write_received(keys, &record)?;
                } else {
                    tx.execute(
                        "INSERT INTO memories(id,user,updated_at,deleted,dirty,kind,importance)
                     VALUES(?1,?2,?3,1,0,'','') ON CONFLICT(id) DO UPDATE SET
                     user=excluded.user, updated_at=excluded.updated_at, deleted=1",
                        params![blob.id, blob.user, blob.updated_at],
                    )?;
                    self.clear_record(&blob.id, false)?;
                }
                changed += 1;
            } else {
                blob.embedding_enc.clear();
                if !empty {
                    hydrate_local(keys, &mut blob)?;
                }
                changed += usize::from(self.put_synced(&blob)?);
            }
        }
        if refetch && self.needs_winner()? {
            bail!("V1 winner missing from refetch");
        }
        self.meta_set("sync_cursor", &cursor.to_string())?;
        tx.commit()?;
        Ok(changed)
    }
}

#[cfg(test)]
#[path = "legacy_tests.rs"]
mod tests;
