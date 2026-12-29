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
                "SELECT o.seq,o.id,
                    CASE WHEN typeof(m.dirty)='integer' AND m.dirty IN (0,1)
                        THEN m.dirty=1 AND o.seq=(SELECT h.seq FROM sync_outbox h
                            WHERE h.id=o.id ORDER BY h.seq DESC LIMIT 1) END
                 FROM sync_outbox o LEFT JOIN memories m ON m.id=o.id
                 WHERE o.op_id=?1 AND o.state='pending'",
                [&op.op_id],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, Option<bool>>(2)?)),
            ).optional()?;
            let Some((seq, id, current)) = identity else {
                // A duplicate or replaced identity cannot acquire authority over current work.
                continue;
            };
            let current = current.ok_or_else(|| anyhow::anyhow!(
                "missing or invalid working memory for pending operation"
            ))?;
            self.connection.execute(
                "UPDATE sync_outbox SET state=?2 WHERE seq=?1 AND state='pending'",
                params![seq, if legacy { "legacy" } else { receipt.status.as_str() }],
            )?;
            if current {
                self.connection.execute("UPDATE memories SET dirty=0 WHERE id=?1", [&id])?;
            }
            if receipt.status == "applied" {
                applied += 1;
            }
        }
        tx.commit()?;
        Ok(applied)
    }
}
