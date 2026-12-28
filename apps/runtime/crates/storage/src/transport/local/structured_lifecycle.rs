//! Local operations on explicitly initialized Preview libraries.
use super::{structured_record, LocalStore};
use anyhow::Result;
use respire_protocol::LocalRecord;
use rusqlite::{params, OptionalExtension};

#[cfg(test)]
#[path = "structured_lifecycle_tests.rs"]
mod tests;

// Restrict JSON processing to receipts. Keep the operation and key mapping
// so an identical retry stays committed and a changed request still conflicts.
const PURGE_RECEIPTS: &str = "UPDATE meta
    SET value=json_set(json_remove(value,'$.item','$.snapshot','$.parent_id'),
                       '$.purged',json('true'))
    WHERE key GLOB 'v1_memory_receipt_*' AND json_extract(value,'$.memory_id')=?1
      AND (json_extract(value,'$.purged') IS NOT 1 OR json_type(value,'$.item') IS NOT NULL
           OR json_type(value,'$.snapshot') IS NOT NULL OR json_type(value,'$.parent_id') IS NOT NULL)";

impl LocalStore {
    pub(super) const MEMORY_RECEIPT_INDEX_SQL: &'static str = "CREATE INDEX IF NOT EXISTS memory_receipt_by_id ON meta(json_extract(value,'$.memory_id'))
             WHERE key GLOB 'v1_memory_receipt_*';";

    /// Install at Preview cutover, outside scoped purges. Older draft fixtures
    /// can still use the meta primary key range for the receipt namespace.
    #[cfg(test)]
    pub fn install_memory_receipt_index(&self) -> Result<()> {
        self.connection.execute_batch(Self::MEMORY_RECEIPT_INDEX_SQL)?;
        Ok(())
    }

    /// Includes reversible tombstones. A permanently cleared ID has no record.
    pub fn read_record(&self, id: &str) -> Result<Option<LocalRecord>> {
        structured_record::read(&self.connection, id)
    }

    /// Decide capture under the same writer lock as first binding, including
    /// compound edits. Offline writes retain their original destination.
    pub fn put_record(&self, record: &LocalRecord) -> Result<()> {
        let edit = || {
            let bound = self.capture_required()?;
            structured_record::write(&self.connection, record, Some(bound))?;
            if bound {
                self.capture_head(record, false)?;
            }
            Ok(())
        };
        if self.connection.is_autocommit() {
            self.write_transaction(edit)
        } else {
            edit()
        }
    }

    /// Capture memory_revision before preparing the edit and its source checks.
    pub fn put_record_checked(&self, record: &LocalRecord, expected_revision: &str) -> Result<()> {
        self.put_diary_record_checked(record, expected_revision, &[])
    }

    /// The revision covers the target, dependencies and duplicate tracks together.
    pub fn put_diary_record_checked(
        &self,
        record: &LocalRecord,
        expected_revision: &str,
        duplicate_ids: &[&str],
    ) -> Result<()> {
        let commit = || {
            if self.memory_revision()? != expected_revision {
                return Err(super::MemorySourceChanged.into());
            }
            self.put_record(record)?;
            for &id in duplicate_ids {
                if id == record.id || !self.forget_record_exact(id)? {
                    return Err(super::MemorySourceChanged.into());
                }
            }
            Ok(())
        };
        // Compound tree edits own their transaction and roll it back as one unit.
        if self.connection.is_autocommit() {
            self.write_transaction(commit)
        } else {
            commit()
        }
    }

    /// Called inside the caller's write transaction, with an exact primary key.
    pub(super) fn forget_record_exact(&self, id: &str) -> Result<bool> {
        let stamp = self.edit_stamp(id)?;
        if !self.capture_required()? {
            return Ok(self.connection.prepare_cached(
                "UPDATE memories SET deleted=1, updated_at=?2, dirty=0
                 WHERE id=?1 AND deleted=0 AND content IS NOT NULL AND (dirty=0 OR
                     (SELECT state FROM sync_outbox WHERE id=?1 ORDER BY seq DESC LIMIT 1)='device_pending')",
            )?.execute(params![id, stamp])? == 1);
        }
        let Some(mut record) = self.read_record(id)? else {
            return Ok(false);
        };
        if record.deleted {
            return Ok(false);
        }
        record.deleted = true;
        record.updated_at = stamp;
        let changed = self.connection.prepare_cached(
            "UPDATE memories SET deleted=1, updated_at=?2, dirty=1
             WHERE id=?1 AND deleted=0 AND content IS NOT NULL",
        )?.execute(params![id, record.updated_at])?;
        anyhow::ensure!(changed == 1, "missing, pending or purged record for update");
        self.capture_head(&record, false)?;
        Ok(true)
    }

    pub fn has_structured_records(&self) -> Result<bool> {
        // Step once so SQLite refreshes cached column metadata after fixture DDL.
        let mut shape = self
            .connection
            .prepare_cached("SELECT * FROM memories LIMIT 0")?;
        shape.exists([])?;
        Ok(shape.column_index("payload_user").is_ok())
    }

    /// The caller holds the writer transaction. Only manual purge advances the
    /// outer timestamp. Remote application and expiry require a clean tombstone.
    pub(super) fn clear_record(&self, id: &str, manual: bool) -> Result<bool> {
        let state = self
            .connection
            .query_row(
                "SELECT deleted, content IS NOT NULL, dirty FROM memories WHERE id=?1",
                [id],
                |row| {
                    Ok((
                        row.get::<_, bool>(0)?,
                        row.get::<_, bool>(1)?,
                        row.get::<_, bool>(2)?,
                    ))
                },
            )
            .optional()?;
        let Some((deleted, present, dirty)) = state else {
            return Ok(false);
        };
        let capture = manual && self.capture_required()?;
        anyhow::ensure!(!dirty || (manual && (!present || capture)), "pending record cannot be cleared");
        anyhow::ensure!(manual || deleted, "expected a winning tombstone");
        self.connection.execute(PURGE_RECEIPTS, [id])?;
        if !present {
            anyhow::ensure!(deleted, "incomplete structured record");
            return Ok(true);
        }
        let stamp = manual.then(|| self.edit_stamp(id)).transpose()?;
        // Updating deleted also runs clear_deleted_retrieval for chunks and generations.
        self.connection.execute(
            "UPDATE memories SET deleted=1, dirty=0, updated_at=coalesce(?2, updated_at),
             ciphertext='', nonce='', embedding_enc='', embedding=NULL, recall_count=0,
             content=NULL, payload_user=NULL, payload_updated_at=NULL, content_head='',
             title='', kind='', tags='', project='', computer='', created_at='', parent_id='',
             importance='', device='', modified_by='', emotion=-1, supersedes='', superseded_by='',
             see_also='[]', extensions='{}', memory_contract=0, summary=NULL, source_refs='[]',
             valid_until=NULL, review_at=NULL, artifact=NULL, verification=NULL WHERE id=?1",
            params![id, stamp],
        )?;
        self.connection
            .execute("DELETE FROM core_artifacts WHERE memory_id=?1", [id])?;
        if capture {
            self.connection.execute("UPDATE memories SET dirty=1 WHERE id=?1", [id])?;
            self.capture_version(id, None, false, None)?;
        }
        Ok(true)
    }
}
