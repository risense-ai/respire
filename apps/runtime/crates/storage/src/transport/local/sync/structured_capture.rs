//! Test-only Preview capture. The caller owns verified store and binding admission.
use super::super::LocalStore;
use anyhow::{ensure, Result};
use respire_protocol::LocalRecord;
use rusqlite::params;
#[cfg(test)]
use rusqlite::{Transaction, TransactionBehavior};

#[cfg(test)]
#[path = "structured_capture_tests.rs"]
mod tests;

impl LocalStore {
    #[cfg(test)]
    pub(crate) fn install_structured_capture(&self) -> Result<()> {
        let tx = Transaction::new_unchecked(&self.connection, TransactionBehavior::Immediate)?;
        tx.prepare("SELECT content, payload_user FROM memories LIMIT 0")?;
        tx.execute_batch(include_str!("structured_capture.sql"))?;
        tx.commit()?;
        Ok(())
    }

    /// Explicit capture fixture driver, including a reversible delete. The mutable head and
    /// witness hashes cannot supply a prior payload. Store it once per operation.
    #[cfg(test)]
    pub fn put_bound_record(&self, record: &LocalRecord) -> Result<()> {
        self.write_transaction(|| {
            super::write(&self.connection, record, Some(true))?;
            self.capture_head(record, false)
        })
    }

    /// The admitted caller owns the writer transaction and head change.
    pub(in crate::transport::local) fn capture_head(
        &self,
        record: &LocalRecord,
        initial: bool,
    ) -> Result<()> {
        self.capture_version(&record.id, Some(&record.payload), initial, None)
    }

    pub(in crate::transport::local) fn capture_version(
        &self,
        id: &str,
        body: Option<&respire_protocol::PayloadV2>,
        initial: bool,
        reviewed: Option<i64>,
    ) -> Result<()> {
        let payload = body.map(|body| self.capture_payload(id, body)).transpose()?;
        let captured = self.connection.execute(
            "INSERT INTO sync_outbox(op_id,id,base_rev,parent_op_id,user,updated_at,deleted,
                                      ciphertext,nonce,state,local_payload)
             SELECT lower(hex(randomblob(16))),id,coalesce(?4,(SELECT rev FROM sync_base WHERE id=?1 AND NOT ?3)),
                    (SELECT op_id FROM sync_outbox WHERE id=?1 AND state IN ('pending','unsealed')
                     ORDER BY seq DESC LIMIT 1),user,updated_at,deleted,'','',
                    CASE WHEN ?2 IS NULL THEN 'pending' ELSE 'unsealed' END,?2
             FROM memories WHERE id=?1 AND (dirty=1 OR ?3)",
            params![id, payload, initial, reviewed],
        )?;
        ensure!(captured == 1, "missing structured pending operation");
        Ok(())
    }
}

#[path = "structured_payload.rs"]
mod structured_payload;

#[path = "seal_outbox.rs"]
mod seal_outbox;
