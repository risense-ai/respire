//! V2 receive policy. The page or deferred materialization transaction owns all writes.
use super::*;
use crate::MemoryEngine;
use respire_protocol::LocalRecord;

#[cfg(test)]
#[path = "received_tests.rs"]
mod tests;

#[path = "compatibility.rs"]
mod compatibility;

pub(super) enum Received {
    Legacy(StoredMemory),
    Body(LocalRecord),
    Purge,
}

impl Received {
    pub(super) fn decode(
        keys: &SessionKeys,
        blob: &StoredMemory,
        structured: bool,
    ) -> Result<Self> {
        let empty = blob.deleted && blob.ciphertext.is_empty();
        if structured {
            if empty {
                anyhow::ensure!(blob.nonce.is_empty(), "incomplete tombstone envelope");
                return Ok(Self::Purge);
            }
            return MemoryEngine::open_record(keys, blob).map(Self::Body);
        }
        let mut local = blob.clone();
        local.embedding_enc.clear();
        if !empty {
            hydrate_local(keys, &mut local)?;
        }
        Ok(Self::Legacy(local))
    }
}

impl LocalStore {
    // Only incoming heads can lose fields through an older writer. Offline
    // edits also use dirty=0, so a table trigger cannot distinguish them.
    pub(in crate::transport::local) fn write_received(
        &self,
        keys: &SessionKeys,
        record: &LocalRecord,
    ) -> Result<()> {
        self.preserve_compatibility_original(keys, record)?;
        super::super::structured_record::write(&self.connection, record, Some(false))
    }

    // A retried page may repair a key failure, but cannot change the event or
    // displace a subsequently received head. Maintenance may have pruned the inbox.
    pub(super) fn retry_received(&self, epoch: &str, change: &Change, wire: &str) -> Result<bool> {
        let retry: Option<bool> = self.connection.query_row(
            "SELECT decode_error<>'' FROM sync_inbox WHERE epoch=?1 AND rev=?2
             AND status=?3 AND op_id IS ?4 AND wire=?5
             UNION ALL SELECT decode_error<>'' FROM sync_remote_heads
             WHERE rev=?2 AND ?3='applied' AND op_id IS ?4 AND wire=?5 AND id=?6 LIMIT 1",
            params![
                epoch,
                change.rev,
                change.status,
                change.op_id,
                wire,
                change.blob.id
            ],
            |row| row.get(0),
        ).optional()?;
        if let Some(retry) = retry {
            return Ok(retry);
        }
        // Missing reclaimed evidence is an already-processed event. Retained
        // but mismatched evidence is still an error, never a successful skip.
        let retained: bool = self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM sync_inbox WHERE epoch=?1 AND rev=?2)
             OR (?3='applied' AND EXISTS(SELECT 1 FROM sync_remote_heads WHERE rev=?2 AND id=?4))",
            params![epoch, change.rev, change.status, change.blob.id],
            |row| row.get(0),
        )?;
        anyhow::ensure!(!retained, "inconsistent received replay");
        Ok(false)
    }

    pub(super) fn publish_received(
        &self,
        keys: &SessionKeys,
        blob: &StoredMemory,
        received: Received,
        rev: i64,
    ) -> Result<()> {
        let pending: bool = self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM sync_outbox WHERE id=?1 AND state IN ('pending','unsealed'))",
            [&blob.id], |row| row.get(0),
        )?;
        if pending {
            return Ok(());
        }
        match received {
            Received::Legacy(local) => {
                if self.protects_diary_working_copy(&local)? {
                    return Ok(());
                }
                self.put_inner_policy(&local, false, true)?;
            }
            Received::Body(record) => {
                if !record.deleted
                    && record.payload.importance == "trivial"
                    && self.structured_diary_conflict(&record.id)?
                {
                    return Ok(());
                }
                self.write_received(keys, &record)?;
            }
            Received::Purge => {
                self.connection.execute(
                    "INSERT INTO memories(id,user,updated_at,deleted,dirty,kind,importance)
                     VALUES(?1,?2,?3,1,0,'','') ON CONFLICT(id) DO UPDATE SET
                     user=excluded.user, updated_at=excluded.updated_at, deleted=1",
                    params![blob.id, blob.user, blob.updated_at],
                )?;
                self.clear_record(&blob.id, false)?;
            }
        }
        self.connection.execute(
            "INSERT INTO sync_base(id,rev) VALUES (?1,?2) ON CONFLICT(id) DO UPDATE SET rev=excluded.rev",
            params![blob.id,rev],
        )?;
        Ok(())
    }

    // A conflict receipt can precede its inbox event. Match the local operation
    // to its processed resolution, never to preserved conversion ciphertext.
    fn structured_diary_conflict(&self, id: &str) -> Result<bool> {
        Ok(self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM memories m JOIN sync_outbox o ON o.id=m.id
             WHERE m.id=?1 AND m.deleted=0 AND m.importance='trivial'
             AND o.state='conflict_saved' AND o.seq=(SELECT max(seq) FROM sync_outbox WHERE id=m.id)
             AND NOT EXISTS(SELECT 1 FROM sync_inbox i JOIN sync_resolutions r
                 ON r.epoch=i.epoch AND r.conflict_rev=i.rev
                 WHERE i.epoch=(SELECT value FROM meta WHERE key='sync_v2_epoch') AND i.op_id=o.op_id))",
            [id], |row| row.get(0),
        )?)
    }
}
