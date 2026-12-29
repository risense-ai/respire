//! Retire a received immutable operation; only its latest capture owns dirty.
use super::*;
use rusqlite::OptionalExtension;

impl LocalStore {
    /// Late receipts retire their operation without clearing a newer captured edit.
    /// The indexed capture sequence also covers equal-time edits and unsealed heads.
    pub fn acknowledge(
        &self,
        sent: &[Operation],
        receipts: &[Receipt],
        legacy: bool,
    ) -> Result<usize> {
        if sent.len() != receipts.len() {
            bail!("sync ack count mismatch");
        }
        let tx = self.connection.unchecked_transaction()?;
        let mut applied = 0;
        for (op, receipt) in sent.iter().zip(receipts) {
            if receipt.op_id != op.op_id
                || !matches!(receipt.status.as_str(), "applied" | "conflict_saved" | "legacy_rejected")
            {
                bail!("sync ack does not match operations");
            }
            let identity = self.connection.query_row(
                "SELECT o.seq,
                    o.id=?2 AND o.user=?3 AND o.ciphertext=?4 AND o.nonce=?5
                    AND o.embedding_enc=?6 AND o.updated_at=?7 AND o.deleted=?8
                    AND o.base_rev IS ?9 AND o.parent_op_id IS ?10,
                    CASE WHEN typeof(m.dirty)='integer' AND m.dirty IN (0,1)
                        THEN m.dirty=1 AND o.seq=(SELECT h.seq FROM sync_outbox h
                            WHERE h.id=o.id ORDER BY h.seq DESC LIMIT 1) END
                 FROM sync_outbox o LEFT JOIN memories m ON m.id=o.id
                 WHERE o.op_id=?1 AND o.state='pending'",
                params![op.op_id, op.blob.id, op.blob.user, op.blob.ciphertext,
                    op.blob.nonce, op.blob.embedding_enc, op.blob.updated_at,
                    i64::from(op.blob.deleted), op.base_rev, op.parent_op_id],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, bool>(1)?, row.get::<_, Option<bool>>(2)?)),
            ).optional()?;
            let Some((seq, matches, current)) = identity else {
                // Retries and receipts for an explicitly rebased history cannot
                // acquire authority over the current working row.
                continue;
            };
            if !matches {
                bail!("sync ack does not match retained operation");
            }
            let current = current.ok_or_else(|| anyhow::anyhow!(
                "missing or invalid working memory for pending operation"
            ))?;
            self.connection.execute(
                "UPDATE sync_outbox SET state=?2 WHERE seq=?1 AND state='pending'",
                params![seq, if legacy { "legacy" } else { receipt.status.as_str() }],
            )?;
            if current {
                self.connection.execute("UPDATE memories SET dirty=0 WHERE id=?1", [&op.blob.id])?;
            }
            if receipt.status == "applied" {
                applied += 1;
            }
        }
        tx.commit()?;
        Ok(applied)
    }
}
