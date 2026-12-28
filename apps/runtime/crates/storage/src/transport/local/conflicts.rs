//! Current remote state, unresolved candidates and small resolution receipts.
use super::LocalStore;
use crate::transport::protocol::*;
use crate::{MemoryEngine, SessionKeys, StoredMemory};
use anyhow::{bail, Result};
use rusqlite::{params, OptionalExtension, Transaction, TransactionBehavior};

impl LocalStore {
    fn conflict_head(&self, epoch: &str, id: &str) -> Result<Option<(i64, StoredMemory)>> {
        let row=self.connection.query_row("SELECT h.rev,h.wire FROM sync_remote_heads h WHERE h.id=?2 AND h.wire<>'' AND ?1=(SELECT value FROM meta WHERE key='sync_v2_epoch')",
            params![epoch,id],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?))).optional()?;
        row.map(|(rev, wire)| Ok((rev, serde_json::from_str(&wire)?)))
            .transpose()
    }

    /// Only content-equivalent records can be processed automatically. A legacy
    /// rejection with different content stays needs_review regardless of its age.
    pub fn classify_conflicts(&self, keys: &SessionKeys, can_resolve: bool) -> Result<()> {
        let mut after = 0;
        while let Some(next) = self.classify_conflicts_batch(keys, can_resolve, after)? {
            after = next;
        }
        Ok(())
    }

    pub fn classify_conflicts_batch(
        &self,
        keys: &SessionKeys,
        can_resolve: bool,
        after: i64,
    ) -> Result<Option<i64>> {
        // Acquire the writer before snapshot reads; a later promotion can fail with SQLITE_BUSY_SNAPSHOT.
        let tx = Transaction::new_unchecked(&self.connection, TransactionBehavior::Immediate)?;
        let epoch = self.meta_get("sync_v2_epoch")?.unwrap_or_default();
        let mut stmt=self.connection.prepare("SELECT i.rev,i.status,i.wire FROM sync_inbox i LEFT JOIN sync_resolutions r ON r.epoch=i.epoch AND r.conflict_rev=i.rev
            WHERE i.rev>?2 AND i.epoch=?1 AND i.status IN ('conflict_saved','legacy_rejected') AND r.conflict_rev IS NULL ORDER BY i.rev LIMIT ?3")?;
        let rows = stmt
            .query_map(params![epoch, after, PUSH_ITEMS as i64], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let next = rows.last().map(|row| row.0);
        for (rev, status, wire) in rows {
            let candidate: StoredMemory = serde_json::from_str(&wire)?;
            let head = self.conflict_head(&epoch, &candidate.id)?;
            let (head_rev, kind, reason) = match head {
                None => (0, "needs_review", "head_not_available"),
                Some((head_rev, current)) => {
                    match MemoryEngine::equivalent_versions(keys, &candidate, &current) {
                        Ok(true) => (
                            head_rev,
                            "equivalent",
                            "same_payload_except_version_timestamp",
                        ),
                        Ok(false) if status == "legacy_rejected" => (
                            head_rev,
                            "needs_review",
                            "legacy_rejection_has_distinct_content",
                        ),
                        Ok(false) => (head_rev, "conflict", "concurrent_distinct_content"),
                        Err(_) => (head_rev, "needs_review", "cannot_decrypt_for_comparison"),
                    }
                }
            };
            self.connection.execute("INSERT INTO sync_conflict_analysis(epoch,rev,kind,head_rev,reason) VALUES(?1,?2,?3,?4,?5)
                ON CONFLICT(epoch,rev) DO UPDATE SET kind=excluded.kind,head_rev=excluded.head_rev,reason=excluded.reason",
                params![epoch,rev,kind,head_rev,reason])?;
            if kind == "equivalent" && can_resolve {
                self.connection.execute("INSERT INTO sync_resolution_outbox(epoch,conflict_rev,action,expected_head_rev) VALUES(?1,?2,'equivalent',?3) ON CONFLICT DO NOTHING",
                    params![epoch,rev,head_rev])?;
            }
        }
        tx.commit()?;
        Ok(next)
    }

    fn store_resolution(&self, epoch: &str, r: &Resolution) -> Result<()> {
        anyhow::ensure!(
            r.seq > 0 && r.head_rev > 0 && r.conflict_rev > 0 && !r.id.is_empty(),
            "invalid resolution identity"
        );
        let mismatch: bool = self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM sync_inbox WHERE epoch=?1 AND rev=?2
               AND (id<>?3 OR status NOT IN ('conflict_saved','legacy_rejected')))
             OR EXISTS(SELECT 1 FROM sync_resolution_outbox WHERE epoch=?1 AND conflict_rev=?2
               AND (action<>?5 OR restore_op_id IS NOT ?7 OR (expected_head_rev<>0 AND expected_head_rev<>?6)))
             OR EXISTS(SELECT 1 FROM sync_resolutions WHERE epoch=?1 AND conflict_rev=?2
               AND (id<>?3 OR seq<>?4 OR action<>?5 OR head_rev<>?6 OR restore_op_id IS NOT ?7))",
            params![epoch,r.conflict_rev,r.id,r.seq,r.action,r.head_rev,r.restore_op_id], |row|row.get(0))?;
        anyhow::ensure!(!mismatch, "resolution evidence mismatch");
        self.connection.execute("INSERT INTO sync_resolutions(epoch,conflict_rev,seq,id,action,head_rev,restore_op_id,processed_at)
            VALUES(?1,?2,?3,?4,?5,?6,?7,?8) ON CONFLICT(epoch,conflict_rev) DO NOTHING",
            params![epoch,r.conflict_rev,r.seq,r.id,r.action,r.head_rev,r.restore_op_id,r.processed_at])?;
        self.connection.execute(
            "DELETE FROM sync_resolution_outbox WHERE epoch=?1 AND conflict_rev=?2",
            params![epoch, r.conflict_rev],
        )?;
        Ok(())
    }

    /// Store dispositions and their independent watermark in one local transaction.
    pub fn apply_resolution_page(&self, page: &ResolutionPage) -> Result<()> {
        let tx = Transaction::new_unchecked(&self.connection, TransactionBehavior::Immediate)?;
        if self.meta_get("sync_v2_epoch")?.as_deref() != Some(page.epoch.as_str()) {
            bail!("resolution epoch mismatch");
        }
        let previous = self
            .meta_get("sync_v2_resolution_cursor")?
            .map(|v| v.parse::<i64>())
            .transpose()?
            .unwrap_or(0);
        if page.cursor < previous
            || page.cursor > page.until
            || (page.has_more && page.cursor == previous)
        {
            bail!("invalid resolution page cursor");
        }
        let mut last = previous;
        for r in &page.resolutions {
            if r.seq <= last || r.seq > page.cursor {
                bail!("invalid resolution page order");
            }
            last = r.seq;
            self.store_resolution(&page.epoch, r)?;
        }
        self.meta_set("sync_v2_resolution_cursor", &page.cursor.to_string())?;
        tx.commit()?;
        Ok(())
    }

    /// Content operations must be acknowledged first; pending restores cannot be
    /// mistaken for successfully handled conflicts after a crash or disconnection.
    pub fn outgoing_resolutions(&self) -> Result<Vec<ResolutionDecision>> {
        self.outgoing_resolutions_through(0, i64::MAX)
    }
    pub fn resolution_boundary(&self) -> Result<i64> {
        Ok(self.connection.query_row("SELECT coalesce(max(conflict_rev),0) FROM sync_resolution_outbox WHERE epoch=(SELECT value FROM meta WHERE key='sync_v2_epoch')", [], |r| r.get(0))?)
    }
    pub fn outgoing_resolutions_through(
        &self,
        after: i64,
        until: i64,
    ) -> Result<Vec<ResolutionDecision>> {
        let epoch = self.meta_get("sync_v2_epoch")?.unwrap_or_default();
        let mut stmt=self.connection.prepare("SELECT r.conflict_rev,r.expected_head_rev,r.action,r.restore_op_id FROM sync_resolution_outbox r
            LEFT JOIN sync_outbox o ON o.op_id=r.restore_op_id WHERE r.epoch=?1 AND r.conflict_rev>?3 AND r.conflict_rev<=?4
            AND (r.restore_op_id IS NULL OR o.state IN ('applied','conflict_saved')) ORDER BY r.conflict_rev LIMIT ?2")?;
        let rows = stmt
            .query_map(params![epoch, PUSH_ITEMS as i64, after, until], |r| {
                Ok(ResolutionDecision {
                    conflict_rev: r.get(0)?,
                    expected_head_rev: r.get(1)?,
                    action: r.get(2)?,
                    restore_op_id: r.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn acknowledge_resolutions(
        &self,
        epoch: &str,
        sent: &[ResolutionDecision],
        reply: &ResolveReply,
    ) -> Result<()> {
        if sent.len() != reply.results.len() {
            bail!("resolution receipt length mismatch");
        }
        let tx = Transaction::new_unchecked(&self.connection, TransactionBehavior::Immediate)?;
        anyhow::ensure!(
            self.meta_get("sync_v2_epoch")?.as_deref() == Some(epoch),
            "resolution epoch mismatch"
        );
        for (decision, result) in sent.iter().zip(&reply.results) {
            if decision.conflict_rev != result.conflict_rev {
                bail!("resolution receipt identity mismatch");
            }
            let active: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM sync_resolution_outbox WHERE epoch=?1 AND conflict_rev=?2
                    AND action=?3 AND expected_head_rev=?4 AND restore_op_id IS ?5)",
                params![epoch,decision.conflict_rev,decision.action,decision.expected_head_rev,decision.restore_op_id],
                |row| row.get(0))?;
            if !active {
                continue;
            }
            match (&*result.outcome, &result.resolution) {
                ("processed", Some(record))
                    if record.conflict_rev == decision.conflict_rev
                        && record.action == decision.action
                        && record.restore_op_id == decision.restore_op_id
                        && (decision.restore_op_id.is_some()
                            || record.head_rev == decision.expected_head_rev) =>
                {
                    self.store_resolution(epoch, record)?
                }
                ("stale", None) => {
                    self.connection.execute(
                        "DELETE FROM sync_resolution_outbox WHERE epoch=?1 AND conflict_rev=?2",
                        params![epoch, decision.conflict_rev],
                    )?;
                    self.connection.execute("UPDATE sync_conflict_analysis SET reason='head_changed_or_restoration_conflicted' WHERE epoch=?1 AND rev=?2",params![epoch,decision.conflict_rev])?;
                }
                _ => bail!("invalid resolution receipt"),
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Link an explicit recovery to the immutable outgoing operation in the same
    /// transaction that saved the recovered content (also used by sync-restore).
    pub(super) fn track_restoration(
        &self,
        epoch: &str,
        rev: i64,
        id: &str,
        action: &str,
    ) -> Result<()> {
        let local = self.is_local_compatibility_version(epoch, rev)?;
        if self.meta_get("sync_v2_epoch")?.as_deref() != Some(epoch) && !local {
            return Ok(());
        }
        let eligible:bool=self.connection.query_row("SELECT EXISTS(SELECT 1 FROM sync_inbox i WHERE i.epoch=?1 AND i.rev=?2 AND i.id=?3
            AND i.status IN ('conflict_saved','legacy_rejected') AND NOT EXISTS(SELECT 1 FROM sync_resolutions r WHERE r.epoch=i.epoch AND r.conflict_rev=i.rev))",
            params![epoch,rev,id],|r|r.get(0))?;
        if !eligible {
            return Ok(());
        }
        let op: String = self.connection.query_row(
            "SELECT op_id FROM sync_outbox WHERE seq=(
                SELECT max(seq) FROM sync_outbox WHERE id=?1) AND state IN ('pending','unsealed')",
            [id],
            |row| row.get(0),
        )?;
        self.connection.execute("INSERT INTO sync_resolution_outbox(epoch,conflict_rev,action,expected_head_rev,restore_op_id)
            VALUES(?1,?2,?3,0,?4)",
            params![epoch,rev,action,op])?;
        Ok(())
    }

    /// Explicit decisions preserve history. Merge edits current metadata; take_incoming
    /// preserves the candidate's deletion intent rather than silently resurrecting it.
    pub fn queue_conflict_resolution(
        &self,
        keys: &SessionKeys,
        epoch: &str,
        rev: i64,
        inspected_head_rev: i64,
        action: &str,
        content: Option<&str>,
    ) -> Result<()> {
        // The epoch check, the head read and the op creation must share one write lock so a
        // swapped-database snapshot cannot slip in between them.
        let tx = Transaction::new_unchecked(&self.connection, TransactionBehavior::Immediate)?;
        if self.meta_get("sync_v2_epoch")?.as_deref() != Some(epoch) {
            bail!("sync the current epoch first; older epoch versions can be restored with sync-restore");
        }
        if self.meta_get("sync_v2_resolution_support")?.as_deref() != Some("1") {
            bail!("server does not support conflict handling yet; upgrade the server");
        }
        if !matches!(action, "keep_current" | "take_incoming" | "merge") {
            bail!("invalid resolution action");
        }
        if (action == "merge") != content.is_some() {
            bail!("only merge needs --content");
        }
        if let Some(previous) = self.processed_conflict_action(epoch, rev)? {
            if previous != action || action == "merge" {
                bail!("this record is already resolved and no new version was created; use update or sync-restore to change it again");
            }
            tx.commit()?;
            return Ok(());
        }
        let (id,wire): (String,String) = tx.query_row(
            "SELECT id,wire FROM sync_inbox WHERE epoch=?1 AND rev=?2 AND status IN ('conflict_saved','legacy_rejected')",
            params![epoch,rev],|r|Ok((r.get(0)?,r.get(1)?)))?;
        let candidate: StoredMemory = serde_json::from_str(&wire)?;
        anyhow::ensure!(candidate.id == id, "conflict identity mismatch");
        // A retry for the same candidate against the reviewed head reuses the immutable op. A
        // server rejection must not mint a new op_id either, or repeated calls keep piling up
        // conflict_saved history.
        if action == "take_incoming" {
            let prior: Option<bool> = self
                .connection
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sync_resolution_outbox r
                    JOIN sync_outbox o ON o.op_id=r.restore_op_id
                    WHERE r.epoch=i.epoch AND r.conflict_rev=i.conflict_rev
                    AND r.restore_op_id=i.op_id AND r.action='take_incoming'
                    AND o.state IN ('pending','unsealed','applied','conflict_saved'))
                 FROM sync_recovery_intents i
                 WHERE i.epoch=?1 AND i.conflict_rev=?2 AND i.head_rev=?3",
                    params![epoch, rev, inspected_head_rev],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(queued) = prior {
                if !queued {
                    bail!("this recovery was already attempted or invalidated by a sync reset; refresh sync-conflicts and inspect the new head before retrying");
                }
                tx.commit()?;
                return Ok(());
            }
        }
        let queued: Option<(String,i64)> = tx
            .query_row(
                "SELECT action,expected_head_rev FROM sync_resolution_outbox WHERE epoch=?1 AND conflict_rev=?2",
                params![epoch, rev],
                |row| Ok((row.get(0)?,row.get(1)?)),
            )
            .optional()?;
        if let Some((previous, expected)) = queued {
            anyhow::ensure!(
                previous == "keep_current" && action == previous && expected == inspected_head_rev,
                "resolution already queued"
            );
        }
        let (head_rev, current) = self
            .conflict_head(epoch, &candidate.id)?
            .ok_or_else(|| anyhow::anyhow!("sync the current version first"))?;
        if head_rev != inspected_head_rev {
            bail!(
                "current version changed; re-run sync-conflicts --refresh and use its current.rev"
            );
        }
        if action == "keep_current" {
            self.connection.execute("INSERT INTO sync_resolution_outbox(epoch,conflict_rev,action,expected_head_rev) VALUES(?1,?2,'keep_current',?3)
                ON CONFLICT DO NOTHING",params![epoch,rev,head_rev])?;
        } else {
            self.require_restorable(&candidate.id)?;
            let base: Option<i64> = self
                .connection
                .query_row(
                    "SELECT rev FROM sync_base WHERE id=?1",
                    [&candidate.id],
                    |r| r.get(0),
                )
                .optional()?;
            let undecodable: bool = self.connection.query_row(
                "SELECT decode_error<>'' FROM sync_remote_heads WHERE id=?1 AND rev=?2",
                params![candidate.id, head_rev],
                |r| r.get(0),
            )?;
            let recovery = undecodable && MemoryEngine::open(keys, &current).is_err();
            if recovery && action != "take_incoming" {
                bail!("current revision is undecodable; inspect a readable candidate and use take-incoming with its current head revision");
            }
            let structured = self.has_structured_records()?;
            let preserved_diary = if recovery || current.deleted || base == Some(head_rev) {
                false
            } else if structured {
                // Only the reviewed diary branch may bypass a missing applied base.
                MemoryEngine::open_record(keys, &current)?
                    .payload
                    .importance
                    == "trivial"
                    && tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM memories m JOIN sync_outbox o ON o.id=m.id
                         JOIN sync_inbox i ON i.op_id=o.op_id AND i.id=m.id
                         WHERE i.epoch=?1 AND i.rev=?2 AND m.id=?3 AND m.importance='trivial'
                         AND m.deleted=0 AND o.state='conflict_saved' AND o.updated_at=m.updated_at
                         AND o.seq=(SELECT max(seq) FROM sync_outbox WHERE id=m.id))",
                        params![epoch, rev, candidate.id],
                        |row| row.get(0),
                    )?
            } else {
                let mut inspected = current.clone();
                crate::hydrate_local(keys, &mut inspected)?;
                self.protects_diary_working_copy(&inspected)?
            };
            if base != Some(head_rev) && !recovery && !preserved_diary {
                bail!("current content is not applied; finish sync first");
            }
            let mut stamp = self.edit_stamp(&candidate.id)?;
            if (recovery || preserved_diary)
                && !super::super::compare_timestamps(&stamp, &current.updated_at)?.is_gt()
            {
                // The server requires both the inspected CAS revision and a
                // monotonic timestamp. This head was not installed in the
                // working copy, so its local edit clock alone can be behind it.
                stamp = super::super::timestamp_after(Some(&current.updated_at))?;
            }
            let mut selected = if action == "merge" {
                current
            } else {
                candidate
            };
            selected.deleted = selected.deleted && action == "take_incoming";
            anyhow::ensure!(
                !selected.ciphertext.is_empty() || selected.deleted,
                "this version has no mergeable content"
            );
            self.write_restoration(&tx, keys, &mut selected, &stamp, content, Some(head_rev))?;
            self.track_restoration(epoch, rev, &selected.id, action)?;
            if recovery || preserved_diary || action == "take_incoming" {
                // Only the new, unexposed resolution operation may use the
                // explicitly inspected head. The working copy's sync_base is
                // still its last applied revision; server CAS remains required.
                let op_id: String = self.connection.query_row(
                    "SELECT restore_op_id FROM sync_resolution_outbox WHERE epoch=?1 AND conflict_rev=?2",
                    params![epoch, rev], |r| r.get(0),
                )?;
                if (recovery || preserved_diary) && !structured {
                    let changed = self.connection.execute(
                        "UPDATE sync_outbox SET base_rev=?1 WHERE op_id=?2 AND id=?3
                        AND state='pending' AND parent_op_id IS NULL",
                        params![head_rev, op_id, selected.id],
                    )?;
                    anyhow::ensure!(changed == 1, "recovery operation was not queued safely");
                }
                if recovery || action == "take_incoming" {
                    self.connection.execute(
                        "INSERT INTO sync_recovery_intents(epoch,conflict_rev,head_rev,op_id) VALUES(?1,?2,?3,?4)",
                        params![epoch, rev, head_rev, op_id],
                    )?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn conflict_metrics(&self) -> Result<(i64, i64, i64, i64)> {
        let epoch = self.meta_get("sync_v2_epoch")?.unwrap_or_default();
        let total: i64 = self.connection.query_row(
            "SELECT (SELECT count(*) FROM sync_inbox i
                WHERE i.status IN ('conflict_saved','legacy_rejected') AND NOT EXISTS(
                    SELECT 1 FROM sync_resolutions r WHERE r.epoch=i.epoch AND r.conflict_rev=i.rev))
                + (SELECT count(*) FROM sync_resolutions)", [], |r| r.get(0),
        )?;
        let processed: i64 = self.connection.query_row(
            "SELECT count(*) FROM sync_resolutions WHERE epoch=?1",
            [&epoch],
            |r| r.get(0),
        )?;
        let old: i64 = self.connection.query_row(
            "SELECT (SELECT count(*) FROM sync_inbox i WHERE i.epoch<>?1
                AND i.status IN ('conflict_saved','legacy_rejected') AND NOT EXISTS(
                    SELECT 1 FROM sync_resolutions r WHERE r.epoch=i.epoch AND r.conflict_rev=i.rev))
                + (SELECT count(*) FROM sync_resolutions WHERE epoch<>?1)", [&epoch], |r| r.get(0),
        )?;
        let resolving: i64 = self.connection.query_row(
            "SELECT count(*) FROM sync_resolution_outbox WHERE epoch=?1",
            [&epoch],
            |r| r.get(0),
        )?;
        Ok((total, processed, old, resolving))
    }

    pub fn processed_conflict_action(&self, epoch: &str, rev: i64) -> Result<Option<String>> {
        Ok(self
            .connection
            .query_row(
                "SELECT action FROM sync_resolutions WHERE epoch=?1 AND conflict_rev=?2",
                params![epoch, rev],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// A review view contains plaintext only on the user's own client, never on the server.
    pub fn list_conflicts<'k>(
        &self,
        keys: impl Into<Option<&'k SessionKeys>>,
        id: Option<&str>,
        include_processed: bool,
    ) -> Result<Vec<serde_json::Value>> {
        let epoch = self.meta_get("sync_v2_epoch")?.unwrap_or_default();
        let mut stmt=self.connection.prepare("SELECT i.epoch,i.rev,i.id,i.status,i.wire,a.kind,a.reason,r.action,o.action FROM sync_inbox i
            LEFT JOIN sync_conflict_analysis a ON a.epoch=i.epoch AND a.rev=i.rev
            LEFT JOIN sync_resolutions r ON r.epoch=i.epoch AND r.conflict_rev=i.rev
            LEFT JOIN sync_resolution_outbox o ON o.epoch=i.epoch AND o.conflict_rev=i.rev
            WHERE i.status IN ('conflict_saved','legacy_rejected') AND (?1 IS NULL OR i.id=?1)
            AND (?2 OR ((i.epoch=?3 OR a.reason='incoming_compatibility_field_loss') AND r.conflict_rev IS NULL)) ORDER BY i.rev DESC LIMIT 200")?;
        let rows = stmt
            .query_map(params![id, include_processed, epoch], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    r.get::<_, Option<String>>(6)?,
                    r.get::<_, Option<String>>(7)?,
                    r.get::<_, Option<String>>(8)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let keys = keys.into();
        let describe = |b: &StoredMemory| -> serde_json::Value {
            let Some(keys) = keys else {
                return serde_json::json!({"deleted":b.deleted,"locked":true});
            };
            match MemoryEngine::open(keys, b) {
                Ok(entry) => serde_json::json!({"deleted":b.deleted,"entry":entry}),
                Err(_) => serde_json::json!({"deleted":b.deleted,"decode_error":"version unavailable"}),
            }
        };
        let mut result = Vec::new();
        for (scope, rev, id, status, wire, kind, reason, processed, queued) in rows {
            let candidate: StoredMemory = serde_json::from_str(&wire)?;
            let head = if scope == epoch {
                self.conflict_head(&scope, &id)?
            } else {
                None
            };
            let state = if scope != epoch {
                "historical_epoch"
            } else if processed.is_some() {
                "processed"
            } else if queued.is_some() {
                "resolving"
            } else {
                "pending"
            };
            result.push(serde_json::json!({"epoch":scope,"rev":rev,"id":id,"original_status":status,"kind":kind,"reason":reason,
                "state":state,"resolution":processed,"queued_action":queued,"candidate":describe(&candidate),
                "current_scope":"remote_canonical",
                "current":head.map(|(rev,b)|serde_json::json!({"rev":rev,"value":describe(&b)}))}));
        }
        if include_processed {
            let mut stmt = self.connection.prepare(
                "SELECT r.epoch,r.conflict_rev,r.id,r.action FROM sync_resolutions r
                WHERE (?1 IS NULL OR r.id=?1) AND NOT EXISTS(
                    SELECT 1 FROM sync_inbox i WHERE i.epoch=r.epoch AND i.rev=r.conflict_rev)
                ORDER BY r.conflict_rev DESC LIMIT 200",
            )?;
            for row in stmt.query_map([id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })? {
                let (scope, rev, id, action) = row?;
                result.push(serde_json::json!({
                    "epoch":scope, "rev":rev, "id":id,
                    "state":if scope == epoch { "processed" } else { "historical_epoch" },
                    "resolution":action, "candidate":null, "current":null,
                    "payload_reclaimed":true
                }));
            }
            result.sort_by_key(|row| std::cmp::Reverse(row["rev"].as_i64()));
            result.truncate(200);
        }
        Ok(result)
    }
}

#[cfg(test)]
#[path = "conflicts/tests.rs"]
mod tests;
