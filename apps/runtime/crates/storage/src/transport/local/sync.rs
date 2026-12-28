//! Durable outgoing versions and atomic incoming pages.
use super::LocalStore;
use crate::transport::protocol::*;
use crate::{hydrate_local, SessionKeys, StoredMemory};
use anyhow::{bail, Result};
use rusqlite::{params, OptionalExtension, Transaction, TransactionBehavior};

// Include terminal versions in the head seek. After pruning a newer head,
// a clean memory must never promote an older pending ancestor.
// An orphan must return NULL even for an older operation (NULL AND false is false).
const RECEIPT_LOOKUP: &str = "SELECT o.seq, o.id=?2, CASE WHEN m.id IS NOT NULL THEN m.dirty=1 AND o.seq=(
    SELECT h.seq FROM sync_outbox h WHERE h.id=o.id ORDER BY h.seq DESC LIMIT 1
) END FROM sync_outbox o LEFT JOIN memories m ON m.id=o.id
WHERE o.op_id=?1 AND o.state='pending'";

#[derive(Debug)]
pub struct SyncVersionNotFound;

impl std::fmt::Display for SyncVersionNotFound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("version is no longer retained locally")
    }
}

impl std::error::Error for SyncVersionNotFound {}

#[cfg(test)]
#[path = "sync_diary_tests.rs"]
mod diary_tests;

impl LocalStore {
    /// A transport conflict receipt is not permission to discard a confirmed
    /// diary working copy. Keep distinct live diary branches visible until an
    /// explicit resolution; the canonical head and conflict bytes remain intact.
    pub(super) fn protects_diary_working_copy(&self, incoming: &StoredMemory) -> Result<bool> {
        if incoming.deleted || incoming.local_importance != "trivial" {
            return Ok(false);
        }
        Ok(self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM memories m WHERE m.id=?1 AND m.deleted=0 AND m.importance='trivial'
            AND (m.ciphertext<>?2 OR m.nonce<>?3 OR m.updated_at<>?4)
            AND (EXISTS(SELECT 1 FROM sync_outbox o WHERE o.id=m.id AND o.state='conflict_saved'
                AND o.ciphertext=m.ciphertext AND o.nonce=m.nonce AND o.updated_at=m.updated_at AND o.deleted=m.deleted
                AND NOT EXISTS(SELECT 1 FROM sync_inbox i JOIN sync_resolutions r ON r.epoch=i.epoch AND r.conflict_rev=i.rev
                    WHERE i.epoch=(SELECT value FROM meta WHERE key='sync_v2_epoch') AND i.op_id=o.op_id))
            OR EXISTS(SELECT 1 FROM sync_inbox i WHERE i.epoch=(SELECT value FROM meta WHERE key='sync_v2_epoch')
                AND i.id=m.id AND i.status IN ('conflict_saved','legacy_rejected') AND json_valid(i.wire)
                AND json_extract(i.wire,'$.ciphertext')=m.ciphertext AND json_extract(i.wire,'$.nonce')=m.nonce
                AND json_extract(i.wire,'$.updated_at')=m.updated_at AND json_extract(i.wire,'$.deleted')=m.deleted
                AND NOT EXISTS(SELECT 1 FROM sync_resolutions r WHERE r.epoch=i.epoch AND r.conflict_rev=i.rev))))",
            params![incoming.id, incoming.ciphertext, incoming.nonce, incoming.updated_at], |r| r.get(0),
        )?)
    }

    /// Read a bounded immutable batch; the same op_id always carries the same bytes.
    pub fn outgoing(&self) -> Result<Vec<Operation>> {
        self.outgoing_through(i64::MAX)
    }

    /// Move the current remote state out of the transport history before reclaiming it.
    pub(super) fn initialize_sync_storage(&self) -> Result<()> {
        let tx = Transaction::new_unchecked(&self.connection, TransactionBehavior::Immediate)?;
        Self::initialize_sync_schema(&tx)?;
        tx.commit()?;
        Ok(())
    }

    pub(super) fn initialize_sync_schema(connection: &rusqlite::Connection) -> Result<()> {
        let columns = connection
            .prepare("PRAGMA table_info(sync_remote_heads)")?
            .query_map([], |r| r.get::<_, String>(1))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (name, declaration) in [
            ("wire", "TEXT NOT NULL DEFAULT ''"),
            ("op_id", "TEXT"),
            ("decode_error", "TEXT NOT NULL DEFAULT ''"),
        ] {
            if !columns.iter().any(|column| column == name) {
                connection.execute_batch(&format!(
                    "ALTER TABLE sync_remote_heads ADD COLUMN {name} {declaration}"
                ))?;
            }
        }
        connection.execute_batch(include_str!("sync_revision_schema.sql"))?;
        Self::backfill_sync_heads(connection)
    }

    pub(super) fn backfill_sync_heads(connection: &rusqlite::Connection) -> Result<()> {
        connection.execute(
            "UPDATE sync_remote_heads AS h SET (wire,op_id,decode_error)=(
                SELECT i.wire,i.op_id,i.decode_error FROM sync_inbox i
                WHERE i.epoch=(SELECT value FROM meta WHERE key='sync_v2_epoch')
                AND i.rev=h.rev AND i.id=h.id
            ) WHERE h.wire='' AND EXISTS(
                SELECT 1 FROM sync_inbox i
                WHERE i.epoch=(SELECT value FROM meta WHERE key='sync_v2_epoch')
                AND i.rev=h.rev AND i.id=h.id
            )",
            [],
        )?;
        Ok(())
    }

    /// Run outside a transaction under the runtime's local write gate.
    pub fn maintain_sync_storage(&self) -> Result<()> {
        while self.prune_sync_history()? != 0 {}
        let pages: i64 = self.connection.query_row("PRAGMA page_count", [], |r| r.get(0))?;
        let free: i64 = self.connection.query_row("PRAGMA freelist_count", [], |r| r.get(0))?;
        let page_size: i64 = self.connection.query_row("PRAGMA page_size", [], |r| r.get(0))?;
        let vacuum = free * page_size >= 16 * 1024 * 1024 && free * 4 >= pages;
        let checkpoint_pending = self.meta_get("sync_storage_checkpoint_pending")?.as_deref() == Some("1");
        if !vacuum && !checkpoint_pending {
            return Ok(());
        }
        // A reader can arrive between VACUUM and its checkpoint; retry truncation even with no free pages.
        self.meta_set("sync_storage_checkpoint_pending", "1")?;
        self.connection.busy_timeout(std::time::Duration::from_millis(250))?;
        let compact = (|| -> rusqlite::Result<bool> {
            let busy: i64 = self.connection.query_row(
                "PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
            if busy != 0 {
                return Ok(false);
            }
            if vacuum {
                self.connection.execute_batch("VACUUM")?;
            }
            let busy: i64 = self.connection.query_row(
                "PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
            Ok(busy == 0)
        })();
        self.connection.busy_timeout(std::time::Duration::from_secs(30))?;
        match compact {
            Ok(true) => self.meta_set("sync_storage_checkpoint_pending", "0"),
            Ok(false) => Ok(()),
            Err(rusqlite::Error::SqliteFailure(error, _))
                if matches!(error.code, rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked) => Ok(()),
            Err(rusqlite::Error::SqliteFailure(error, _))
                if matches!(error.code, rusqlite::ErrorCode::DiskFull | rusqlite::ErrorCode::SystemIoFailure) => {
                    eprintln!("automatic SQLite compaction deferred: {error}");
                    Ok(())
                }
            Err(error) => Err(anyhow::anyhow!(error).context(
                "automatic SQLite compaction failed; current memories and pending operations are retained"
            )),
        }
    }

    pub fn outgoing_boundary(&self) -> Result<i64> {
        Ok(self.connection.query_row(
            "SELECT coalesce(max(seq),0) FROM sync_outbox WHERE state IN ('pending','unsealed')",
            [],
            |r| r.get(0),
        )?)
    }

    pub fn outgoing_through(&self, boundary: i64) -> Result<Vec<Operation>> {
        // Preserve the legacy allowance (256 framing bytes and a trailing comma).
        self.outgoing_batch(boundary, PUSH_ITEMS, BATCH_BYTES - 257)
    }

    /// Select a pending prefix within the byte budget inside the items array.
    pub fn outgoing_batch(
        &self,
        boundary: i64,
        item_limit: usize,
        item_bytes: usize,
    ) -> Result<Vec<Operation>> {
        anyhow::ensure!(
            item_limit > 0,
            "server batch limit allows zero items (kept locally)"
        );
        let mut stmt=self.connection.prepare("SELECT op_id,id,base_rev,parent_op_id,user,ciphertext,nonce,embedding_enc,updated_at,deleted FROM sync_outbox WHERE state='pending' AND seq<=?2 ORDER BY seq LIMIT ?1")?;
        let rows = stmt.query_map([item_limit.min(PUSH_ITEMS) as i64, boundary], |r| {
            Ok(Operation {
                op_id: r.get(0)?,
                base_rev: r.get(2)?,
                parent_op_id: r.get(3)?,
                blob: StoredMemory {
                    id: r.get(1)?,
                    user: r.get(4)?,
                    ciphertext: r.get(5)?,
                    nonce: r.get(6)?,
                    embedding_enc: r.get(7)?,
                    updated_at: r.get(8)?,
                    deleted: r.get::<_, i64>(9)? != 0,
                    ..StoredMemory::new_pending(String::new(), String::new())
                },
            })
        })?;
        let mut batch = Vec::new();
        let mut bytes = 0;
        for row in rows {
            let op = row?;
            let size = serde_json::to_vec(&op)?.len() + usize::from(!batch.is_empty());
            if bytes + size > item_bytes {
                if !batch.is_empty() {
                    break;
                }
                bail!(
                    "single sync item exceeds server batch limit: {} (kept locally)",
                    op.blob.id
                );
            }
            bytes += size;
            batch.push(op);
        }
        Ok(batch)
    }

    /// Scope prevents accidentally acknowledging an outbox against a different vault.
    pub fn begin_sync_epoch(&self, epoch: &str) -> Result<()> {
        self.begin_sync_epoch_requeued(epoch).map(|_| ())
    }

    /// Report an identity migration so a finite caller cannot silently expand its scope.
    pub fn begin_sync_epoch_requeued(&self, epoch: &str) -> Result<bool> {
        let mut requeued = false;
        if let Some(old) = self.meta_get("sync_v2_epoch")? {
            if old != epoch {
                bail!(
                    "server sync epoch changed; local edits kept; rebuild the snapshot explicitly"
                );
            }
        } else {
            let tx = Transaction::new_unchecked(&self.connection, TransactionBehavior::Immediate)?;
            let legacy_parent: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM sync_outbox p JOIN sync_outbox c ON c.parent_op_id=p.op_id
                 WHERE p.state IN ('legacy','legacy_rejected') AND c.state IN ('pending','unsealed'))",
                [],
                |row| row.get(0),
            )?;
            if legacy_parent {
                self.requeue_pending()?;
                requeued = true;
            }
            self.meta_set("sync_v2_epoch", epoch)?;
            tx.commit()?;
        }
        Ok(requeued)
    }

    /// Receipts clear only the sent version, never a later local edit.
    pub fn acknowledge(
        &self,
        sent: &[Operation],
        receipts: &[Receipt],
        legacy: bool,
    ) -> Result<usize> {
        self.acknowledge_batch(sent, receipts, legacy, |op, receipt| {
            if receipt.op_id != op.op_id {
                bail!("sync ack does not match operations");
            }
            match (legacy, receipt.status.as_str()) {
                (true, "applied") => Ok("legacy"),
                (true, "legacy_rejected") => Ok("legacy_rejected"),
                (false, "applied") => Ok("applied"),
                (false, "conflict_saved") => Ok("conflict_saved"),
                _ => bail!("invalid sync receipt status"),
            }
        })
    }

    /// V1 returns only ordered flags. The identity comes from the local batch.
    pub fn acknowledge_legacy(&self, sent: &[Operation], replaced: &[bool]) -> Result<usize> {
        self.acknowledge_batch(sent, replaced, true, |_, &accepted| {
            Ok(if accepted { "legacy" } else { "legacy_rejected" })
        })
    }

    fn acknowledge_batch<T>(
        &self,
        sent: &[Operation],
        replies: &[T],
        legacy: bool,
        classify: impl Fn(&Operation, &T) -> Result<&'static str>,
    ) -> Result<usize> {
        if sent.len() != replies.len() {
            bail!("sync ack count mismatch");
        }
        let tx = Transaction::new_unchecked(&self.connection, TransactionBehavior::Immediate)?;
        if legacy {
            self.require_legacy()?;
        }
        let mut applied = 0;
        for (op, reply) in sent.iter().zip(replies) {
            let state = classify(op, reply)?;
            if Self::retire_pending(&tx, &op.op_id, &op.blob.id, state)? {
                if state == "legacy_rejected" {
                    // A winner may predate the incremental cursor. Keep the obligation
                    // in the same transaction as rejection, including across restart.
                    self.meta_set(&format!("sync_v1_refetch:{}", op.blob.id), &op.op_id)?;
                }
                applied += usize::from(matches!(state, "legacy" | "applied"));
            }
        }
        tx.commit()?;
        Ok(applied)
    }

    fn retire_pending(tx: &Transaction<'_>, op_id: &str, id: &str, state: &str) -> Result<bool> {
        let pending = tx
            .query_row(RECEIPT_LOOKUP, params![op_id, id], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, bool>(1)?,
                    row.get::<_, Option<bool>>(2)?,
                ))
            })
            .optional()?;
        let Some((seq, same_object, current)) = pending else {
            return Ok(false); // Already retired, replaced or pruned.
        };
        if !same_object {
            bail!("sync ack object mismatch");
        }
        let Some(current) = current else {
            bail!("sync ack failed: missing memory for pending operation");
        };
        let changed = tx.execute(
            "UPDATE sync_outbox SET state=?2 WHERE seq=?1 AND state='pending'",
            params![seq, state],
        )?;
        if changed != 1 {
            bail!("sync ack failed to retire pending operation");
        }
        if current
            && tx.execute(
                "UPDATE memories SET dirty=0 WHERE id=?1 AND dirty=1",
                [id],
            )? != 1
        {
            bail!("sync ack failed to clear current edit");
        }
        Ok(true)
    }

    /// Raw ciphertext and cursor commit together, even if local keys cannot decode it.
    pub fn apply_page(&self, keys: &SessionKeys, page: &Page, snapshot: bool) -> Result<usize> {
        let key = if snapshot {
            "sync_v2_snapshot_cursor"
        } else {
            "sync_v2_cursor"
        };
        let tx = Transaction::new_unchecked(&self.connection, TransactionBehavior::Immediate)?;
        let structured = self.has_structured_records()?;
        if structured && self.meta_get("sync_v2_epoch")?.as_deref() != Some(&page.epoch) {
            bail!("inactive sync epoch");
        }
        let previous = self
            .meta_get(key)?
            .map(|value| value.parse::<i64>())
            .transpose()?
            .unwrap_or(0);
        if page.cursor < previous
            || page.cursor > page.until
            || (page.has_more && page.cursor == previous)
        {
            bail!("server returned an invalid page cursor");
        }
        let replay = structured && previous == page.cursor && !page.changes.is_empty();
        if !replay && page.changes.iter().any(|change| change.status == "applied") {
            self.retain_reviewed_heads(&page.epoch)?;
        }
        let mut last = if replay { 0 } else { previous };
        for change in &page.changes {
            if change.rev <= last || change.rev > page.cursor {
                bail!("server page version order is wrong");
            }
            last = change.rev;
            let blob = &change.blob;
            if structured && (blob.id.is_empty() || !matches!(
                change.status.as_str(), "applied" | "conflict_saved" | "legacy_rejected"
            )) {
                bail!("invalid sync event");
            }
            let wire = serde_json::to_string(blob)?;
            if replay && !self.retry_received(&page.epoch, change, &wire)? {
                continue;
            }
            let decoded = received::Received::decode(keys, blob, structured);
            let error = decoded.as_ref().err().map(ToString::to_string).unwrap_or_default();
            let saved = tx.execute(
                "INSERT INTO sync_inbox(epoch,rev,id,status,op_id,wire,decode_error)
                 VALUES (?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(epoch,rev) DO UPDATE SET
                 decode_error=excluded.decode_error WHERE sync_inbox.wire=excluded.wire
                 AND sync_inbox.op_id IS excluded.op_id AND (sync_inbox.status=excluded.status
                 OR (sync_inbox.status='reset_saved' AND excluded.status='applied'))",
                params![page.epoch,change.rev,blob.id,change.status,change.op_id,wire,error],
            )?;
            anyhow::ensure!(saved == 1, "inconsistent sync event");
            if change.status == "applied" {
                let current = tx.execute(
                    "INSERT INTO sync_remote_heads(id,rev,wire,op_id,decode_error) VALUES (?1,?2,?3,?4,?5)
                     ON CONFLICT(id) DO UPDATE SET rev=excluded.rev,wire=excluded.wire,
                     op_id=excluded.op_id,decode_error=excluded.decode_error
                     WHERE excluded.rev>=sync_remote_heads.rev",
                    params![blob.id,change.rev,wire,change.op_id,error],
                )?;
                if let (1, Ok(received)) = (current, decoded) {
                    self.publish_received(keys, blob, received, change.rev)?;
                }
            }
        }
        if replay {
            // Retrying evidence cannot rewind a completed snapshot's live cursor.
            tx.commit()?;
            return Ok(0);
        }
        self.meta_set(key, &page.cursor.to_string())?;
        if snapshot {
            self.meta_set("sync_v2_snapshot_until", &page.until.to_string())?;
            if !page.has_more {
                self.meta_set("sync_v2_cursor", &page.cursor.to_string())?;
                self.meta_set("sync_v2_snapshot_done", "1")?;
            }
        }
        tx.commit()?;
        Ok(page.changes.len())
    }

    /// Restore the latest received canonical state after acknowledgments without
    /// re-downloading the full account or destroying pending outgoing versions.
    pub fn materialize_received(&self, keys: &SessionKeys) -> Result<()> {
        let mut after = String::new();
        while let Some(next) = self.materialize_received_batch(keys, &after)? {
            after = next;
        }
        Ok(())
    }

    pub fn materialize_received_batch(
        &self,
        keys: &SessionKeys,
        after: &str,
    ) -> Result<Option<String>> {
        // Materialization reads before writing; reserve the writer before establishing its snapshot.
        let tx = Transaction::new_unchecked(&self.connection, TransactionBehavior::Immediate)?;
        let structured = self.has_structured_records()?;
        let mut stmt = self.connection.prepare(
            "SELECT h.id,h.wire,h.rev FROM sync_remote_heads h
            LEFT JOIN sync_base e ON e.id=h.id
            WHERE h.id>?1 AND h.wire<>'' AND h.decode_error='' AND (e.rev IS NULL OR e.rev<>h.rev)
            AND NOT EXISTS (SELECT 1 FROM sync_outbox o INDEXED BY sync_outbox_unconfirmed
                WHERE o.id=h.id AND o.state='pending')
            AND NOT EXISTS (SELECT 1 FROM sync_outbox o WHERE o.id=h.id AND o.state='unsealed')
            ORDER BY h.id LIMIT ?2",
        )?;
        let wires = stmt
            .query_map(params![after, PUSH_ITEMS as i64], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let next = wires.last().map(|row| row.0.clone());
        for (id, wire, rev) in wires {
            let blob: StoredMemory = serde_json::from_str(&wire)?;
            anyhow::ensure!(blob.id == id, "inconsistent remote head");
            if !structured && tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM memories WHERE id=?1 AND ciphertext=?2 AND updated_at=?3 AND deleted=?4)",
                params![id,blob.ciphertext,blob.updated_at,blob.deleted], |row| row.get::<_,bool>(0),
            )? {
                tx.execute("INSERT INTO sync_base(id,rev) VALUES (?1,?2) ON CONFLICT(id) DO UPDATE SET rev=excluded.rev",params![id,rev])?;
                continue;
            }
            let received = received::Received::decode(keys, &blob, structured)?;
            self.publish_received(keys, &blob, received, rev)?;
        }
        tx.commit()?;
        Ok(next)
    }

    /// Counts have distinct meanings: transport completion is not content equality.
    pub fn sync_counts(&self) -> Result<(i64, i64, i64)> {
        Ok((
            self.connection.query_row(
                "SELECT count(*) FROM sync_outbox WHERE state IN ('pending','unsealed')",
                [],
                |r| r.get(0),
            )?,
            self.connection.query_row(
                "SELECT count(*) FROM sync_inbox i WHERE (i.epoch=(SELECT value FROM meta WHERE key='sync_v2_epoch')
                    OR EXISTS(SELECT 1 FROM sync_conflict_analysis a WHERE a.epoch=i.epoch AND a.rev=i.rev
                        AND a.reason='incoming_compatibility_field_loss'))
                AND i.status IN ('conflict_saved','legacy_rejected') AND NOT EXISTS(SELECT 1 FROM sync_resolutions r WHERE r.epoch=i.epoch AND r.conflict_rev=i.rev)",
                [],
                |r| r.get(0),
            )?,
            self.connection.query_row(
                "SELECT count(*) FROM sync_inbox WHERE decode_error<>''",
                [],
                |r| r.get(0),
            )?,
        ))
    }

    /// Explicit recovery after restoring a server backup. Pending edits get fresh
    /// identities with unknown bases; durable replacement copies permit later reclamation.
    pub fn reset_sync_snapshot(&self) -> Result<()> {
        let tx = self.connection.unchecked_transaction()?;
        self.requeue_pending()?;
        // Ordinary restores and merges can reference a replaced operation without
        // a recovery intent. Reset also invalidates acknowledged recovery bindings.
        self.connection.execute(
            "DELETE FROM sync_resolution_outbox AS r WHERE EXISTS(
                SELECT 1 FROM sync_outbox o WHERE o.op_id=r.restore_op_id AND o.state LIKE 'rebased:%')
             OR EXISTS(
                SELECT 1 FROM sync_recovery_intents i WHERE i.epoch=r.epoch
                AND i.conflict_rev=r.conflict_rev AND i.op_id=r.restore_op_id)",
            [],
        )?;
        // A server backup can replace current content; keep one recovery snapshot, not its edit history.
        self.connection.execute(
            "INSERT INTO sync_inbox(epoch,rev,id,status,op_id,wire,decode_error)
            SELECT (SELECT value FROM meta WHERE key='sync_v2_epoch'),rev,id,'reset_saved',op_id,wire,decode_error
            FROM sync_remote_heads WHERE wire<>''
                AND (SELECT value FROM meta WHERE key='sync_v2_epoch') IS NOT NULL
            ON CONFLICT(epoch,rev) DO UPDATE SET status='reset_saved',
                wire=excluded.wire,op_id=excluded.op_id,decode_error=excluded.decode_error",
            [],
        )?;
        self.connection.execute("DELETE FROM sync_base", [])?;
        self.connection
            .execute("DELETE FROM sync_remote_heads", [])?;
        self.connection
            .execute("DELETE FROM meta WHERE key LIKE 'sync_v2_%'", [])?;
        tx.commit()?;
        Ok(())
    }

    fn requeue_pending(&self) -> Result<()> {
        if self.connection
            .prepare("SELECT 1 FROM sync_outbox WHERE state='unsealed'")?
            .exists([])?
        {
            bail!("cannot rebuild pending ancestry before sealing structured edits");
        }
        let archived = format!("rebased:{}", uuid::Uuid::new_v4());
        self.connection.execute(
            "UPDATE sync_outbox SET state=?1 WHERE state='pending'",
            [&archived],
        )?;
        self.connection.execute("INSERT INTO sync_outbox(op_id,id,user,ciphertext,nonce,embedding_enc,updated_at,deleted)
            SELECT lower(hex(randomblob(16))),id,user,ciphertext,nonce,embedding_enc,updated_at,deleted
            FROM sync_outbox WHERE state=?1 ORDER BY seq",[&archived])?;
        self.connection.execute("UPDATE sync_outbox AS c SET parent_op_id=(SELECT p.op_id FROM sync_outbox p WHERE p.state='pending' AND p.id=c.id AND p.seq<c.seq ORDER BY p.seq DESC LIMIT 1) WHERE c.state='pending'",[])?;
        Ok(())
    }
}

mod history;
mod legacy;
mod received;
mod seal_outbox;

#[cfg(test)]
#[path = "sync/tests.rs"]
mod tests;

#[path = "sync/pending_conversion.rs"]
pub(super) mod pending_conversion;

#[cfg(test)]
mod edit_identity;
