//! Seal immutable snapshots before negotiation. Candidates never reach transport.
use super::{LocalStore, SessionKeys};
use anyhow::{ensure, Result};
use respire_protocol::LocalRecord;
use rusqlite::{params, OptionalExtension};

pub struct OutboxSeal {
    seq: i64,
    op_id: String,
    ciphertext: String,
    nonce: String,
}

impl LocalStore {
    pub fn prepare_outbox_seal(
        &self,
        keys: &SessionKeys,
        boundary: i64,
    ) -> Result<Option<OutboxSeal>> {
        // Resolve local_payload by name only for a matching row. Shipped
        // queues have neither this column nor the unsealed state.
        let next = self
            .connection
            .query_row(
                "SELECT * FROM sync_outbox WHERE state='unsealed' AND seq<=?1
                 ORDER BY seq LIMIT 1",
                [boundary],
                |row| {
                    Ok((
                        row.get("seq")?,
                        row.get("op_id")?,
                        row.get("id")?,
                        row.get("user")?,
                        row.get("updated_at")?,
                        row.get("deleted")?,
                        row.get::<_, Vec<u8>>("local_payload")?,
                    ))
                },
            )
            .optional()?;
        let Some((seq, op_id, id, user, updated_at, deleted, payload)) = next else {
            return Ok(None);
        };
        let record = LocalRecord {
            id,
            user,
            updated_at,
            deleted,
            payload: serde_json::from_slice(&payload)?,
        };
        let sealed = crate::MemoryEngine::seal_record(keys, record)?;
        Ok(Some(OutboxSeal {
            seq,
            op_id,
            ciphertext: sealed.ciphertext,
            nonce: sealed.nonce,
        }))
    }

    pub fn commit_outbox_seal(&self, candidate: OutboxSeal) -> Result<()> {
        ensure!(
            self.connection.is_autocommit(),
            "outbox seal requires independent commit"
        );
        self.apply_outbox_seal(candidate)
    }

    pub(super) fn apply_outbox_seal(&self, candidate: OutboxSeal) -> Result<()> {
        let changed = self.connection.execute(
            "UPDATE sync_outbox SET ciphertext=?3,nonce=?4,local_payload=NULL,state='pending'
             WHERE seq=?1 AND op_id=?2 AND state='unsealed'",
            params![
                candidate.seq,
                candidate.op_id,
                candidate.ciphertext,
                candidate.nonce
            ],
        )?;
        if changed == 0 {
            // Another worker may have committed and even acknowledged the winner.
            let unresolved: bool = self.connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM sync_outbox WHERE seq=?1 AND state='unsealed')",
                [candidate.seq],
                |row| row.get(0),
            )?;
            ensure!(!unresolved, "outbox seal was not committed");
        }
        Ok(())
    }
}
