use super::*;
use rusqlite::OptionalExtension;

impl LocalStore {
    // Maintenance may have reclaimed the inbox copy before review. Restore it
    // in the page transaction while the remote head still owns the exact wire.
    // Merge and restore send expected_head_rev=0. Their queued operation owns
    // the base revision until the decision is processed or invalidated.
    pub(super) fn retain_reviewed_heads(&self, epoch: &str) -> Result<()> {
        self.connection.execute(
            "WITH reviewed(conflict_rev,head_rev) AS (
                SELECT a.conflict_rev,a.head_rev FROM sync_recovery_intents a
                WHERE a.epoch=?1 AND NOT EXISTS(SELECT 1 FROM sync_resolutions r
                    WHERE r.epoch=a.epoch AND r.conflict_rev=a.conflict_rev)
                UNION SELECT conflict_rev,expected_head_rev FROM sync_resolution_outbox
                    WHERE epoch=?1 AND expected_head_rev>0
                UNION SELECT r.conflict_rev,o.base_rev FROM sync_resolution_outbox r
                    JOIN sync_outbox o ON o.op_id=r.restore_op_id
                    WHERE r.epoch=?1 AND o.base_rev>0
             )
             INSERT INTO sync_inbox(epoch,rev,id,status,op_id,wire,decode_error)
             SELECT ?1,h.rev,h.id,'applied',h.op_id,h.wire,h.decode_error FROM reviewed v
             JOIN sync_inbox i ON i.epoch=?1 AND i.rev=v.conflict_rev
             JOIN sync_remote_heads h ON h.id=i.id AND h.rev=v.head_rev
             WHERE h.wire<>'' AND ?1=(SELECT value FROM meta WHERE key='sync_v2_epoch')
               AND NOT EXISTS(SELECT 1 FROM sync_inbox WHERE epoch=?1 AND rev=h.rev)
             ON CONFLICT(epoch,rev) DO NOTHING",
            [epoch],
        )?;
        Ok(())
    }

    /// Reclaim completed payloads, keeping immutable unconfirmed operations and their dependencies.
    pub(super) fn prune_sync_history(&self) -> Result<usize> {
        let tx = Transaction::new_unchecked(&self.connection, TransactionBehavior::Immediate)?;
        // A reset can invalidate a queued decision before its recovery intent is resolved.
        // Keep both the attempted operation and the inspected revision across that gap.
        let structured = self.has_structured_records()?;
        let outgoing = self.connection.execute(
            "DELETE FROM sync_outbox WHERE seq IN (
                SELECT o.seq FROM sync_outbox o WHERE
                (o.state='applied' OR o.state LIKE 'rebased:%'
                    OR (o.state IN ('conflict_saved','legacy_rejected') AND EXISTS(
                        SELECT 1 FROM sync_inbox i WHERE i.op_id=o.op_id AND i.id=o.id
                        AND i.status=o.state AND i.decode_error=''
                        AND ((NOT ?1 AND o.state='conflict_saved') OR EXISTS(
                            SELECT 1 FROM sync_resolutions r WHERE r.epoch=i.epoch
                            AND r.conflict_rev=i.rev AND r.id=i.id))))
                    OR (o.state='legacy' AND (?1 OR EXISTS(
                        SELECT 1 FROM memories m WHERE m.id=o.id AND m.ciphertext=o.ciphertext
                        AND m.nonce=o.nonce AND m.updated_at=o.updated_at AND m.deleted=o.deleted))))
                AND NOT EXISTS(SELECT 1 FROM sync_inbox i WHERE ?1 AND i.op_id=o.op_id
                    AND i.id=o.id AND i.status IN ('conflict_saved','legacy_rejected')
                    AND NOT EXISTS(SELECT 1 FROM sync_resolutions r WHERE r.epoch=i.epoch
                        AND r.conflict_rev=i.rev AND r.id=i.id))
                AND NOT EXISTS(SELECT 1 FROM sync_outbox c
                    WHERE c.state='pending' AND c.parent_op_id=o.op_id)
                AND NOT EXISTS(SELECT 1 FROM sync_outbox c
                    WHERE c.id=o.id AND c.state='unsealed' AND c.parent_op_id=o.op_id)
                AND o.op_id NOT IN (SELECT restore_op_id FROM sync_resolution_outbox
                    WHERE restore_op_id IS NOT NULL)
                AND o.op_id NOT IN (SELECT a.op_id FROM sync_recovery_intents a
                    WHERE NOT EXISTS(SELECT 1 FROM sync_resolutions r
                        WHERE r.epoch=a.epoch AND r.conflict_rev=a.conflict_rev))
                LIMIT 1000
            )",
            [structured],
        )?;
        let incoming = self.connection.execute(
            "DELETE FROM sync_inbox WHERE rowid IN (
                SELECT i.rowid FROM sync_inbox i WHERE
                i.decode_error='' AND ((i.status='applied' AND NOT EXISTS(
                    SELECT 1 FROM sync_remote_heads h WHERE h.id=i.id AND h.rev=i.rev AND h.wire=''))
                    OR (i.status='reset_saved' AND EXISTS(
                        SELECT 1 FROM sync_remote_heads h WHERE h.id=i.id AND h.op_id=i.op_id
                            AND h.wire=i.wire AND h.decode_error=''))
                    OR (i.status IN ('conflict_saved','legacy_rejected') AND EXISTS(
                        SELECT 1 FROM sync_resolutions r
                        WHERE r.epoch=i.epoch AND r.conflict_rev=i.rev AND r.id=i.id)))
                AND (i.epoch,i.rev) NOT IN (
                    SELECT a.epoch,a.head_rev FROM sync_recovery_intents a
                    WHERE NOT EXISTS(SELECT 1 FROM sync_resolutions r
                        WHERE r.epoch=a.epoch AND r.conflict_rev=a.conflict_rev)
                    UNION ALL SELECT epoch,expected_head_rev FROM sync_resolution_outbox
                    WHERE expected_head_rev>0
                    UNION ALL SELECT r.epoch,o.base_rev FROM sync_resolution_outbox r
                    JOIN sync_outbox o ON o.op_id=r.restore_op_id
                    WHERE o.base_rev>0)
                AND NOT EXISTS(SELECT 1 FROM sync_resolution_outbox r
                    WHERE r.epoch=i.epoch AND r.conflict_rev=i.rev)
                AND NOT EXISTS(SELECT 1 FROM sync_outbox o WHERE o.op_id=i.op_id)
                LIMIT 1000
            )",
            [],
        )?;
        let analysis = self.connection.execute(
            "DELETE FROM sync_conflict_analysis WHERE rowid IN (
                SELECT a.rowid FROM sync_conflict_analysis a WHERE NOT EXISTS(
                    SELECT 1 FROM sync_inbox i WHERE i.epoch=a.epoch AND i.rev=a.rev)
                LIMIT 1000
            )",
            [],
        )?;
        tx.commit()?;
        Ok(outgoing + incoming + analysis)
    }

    /// Read recoverable encrypted versions without moving either sync cursor.
    pub fn sync_history(&self, id: Option<&str>) -> Result<Vec<serde_json::Value>> {
        self.read_history(id, false)
    }

    /// Only explicit local inspection may expose unsealed business data.
    pub fn local_history(&self, id: Option<&str>) -> Result<Vec<serde_json::Value>> {
        self.read_history(id, true)
    }

    fn read_history(&self, id: Option<&str>, include_local: bool) -> Result<Vec<serde_json::Value>> {
        // Paused/read-only libraries intentionally keep their old schema until normal service resumes.
        let current_heads: bool = self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('sync_remote_heads') WHERE name='wire')",
            [],
            |r| r.get(0),
        )?;
        let incoming = if current_heads {
            "SELECT epoch,rev,status,op_id,wire FROM sync_inbox WHERE (?1 IS NULL OR id=?1)
            UNION ALL SELECT (SELECT value FROM meta WHERE key='sync_v2_epoch'),h.rev,'applied',h.op_id,h.wire
            FROM sync_remote_heads h WHERE (?1 IS NULL OR h.id=?1) AND h.wire<>''
            AND NOT EXISTS(SELECT 1 FROM sync_inbox i WHERE i.epoch=(SELECT value FROM meta WHERE key='sync_v2_epoch') AND i.rev=h.rev)
            ORDER BY rev DESC LIMIT 200"
        } else {
            "SELECT epoch,rev,status,op_id,wire FROM sync_inbox WHERE (?1 IS NULL OR id=?1) ORDER BY rev DESC LIMIT 200"
        };
        let mut stmt = self.connection.prepare(incoming)?;
        let mut out=stmt.query_map([id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?,r.get::<_,String>(2)?,r.get::<_,Option<String>>(3)?,r.get::<_,String>(4)?)))?
            .map(|row| {let (epoch,rev,status,op_id,wire)=row?;Ok(serde_json::json!({"epoch":epoch,"rev":rev,"status":status,"op_id":op_id,"blob":serde_json::from_str::<serde_json::Value>(&wire)?}))})
            .collect::<Result<Vec<_>>>()?;
        // Pre-upgrade queues lack local_payload. Only unsealed rows need that column.
        let mut stmt = self.connection.prepare(
            "SELECT * FROM sync_outbox WHERE (?1 IS NULL OR id=?1) ORDER BY seq DESC LIMIT 200",
        )?;
        let mut rows = stmt.query([id])?;
        while let Some(row) = rows.next()? {
            let op_id: String = row.get("op_id")?;
            let id: String = row.get("id")?;
            let status: String = row.get("state")?;
            let deleted: bool = row.get("deleted")?;
            let mut version = serde_json::json!({"op_id":op_id, "status":status});
            if status == "unsealed" && include_local {
                version["deleted"] = serde_json::json!(deleted);
                let payload: respire_protocol::PayloadV2 =
                    serde_json::from_slice(row.get_ref("local_payload")?.as_blob()?)?;
                version["entry"] = serde_json::to_value(payload.into_entry(id).map_err(anyhow::Error::msg)?)?;
            } else {
                version["blob"] = serde_json::json!({
                    "id": id, "user": row.get::<_, String>("user")?,
                    "ciphertext": row.get::<_, String>("ciphertext")?,
                    "nonce": row.get::<_, String>("nonce")?,
                    "updated_at": row.get::<_, String>("updated_at")?,
                    "deleted": deleted, "embedding_enc": ""
                });
            }
            out.push(version);
        }
        Ok(out)
    }

    /// Stage an explicitly requested version for restoration without moving sync cursors.
    pub fn cache_history(&self, page: &Page) -> Result<()> {
        let tx = self.connection.unchecked_transaction()?;
        for c in &page.changes {
            let saved = tx.execute(
                "INSERT INTO sync_inbox(epoch,rev,id,status,op_id,wire,decode_error)
                 VALUES(?1,?2,?3,?4,?5,?6,'awaiting history decode')
                 ON CONFLICT(epoch,rev) DO UPDATE SET decode_error=CASE
                    WHEN sync_inbox.decode_error='' THEN excluded.decode_error ELSE sync_inbox.decode_error END
                 WHERE sync_inbox.wire=excluded.wire AND sync_inbox.op_id IS excluded.op_id
                    AND sync_inbox.id=excluded.id AND sync_inbox.status=excluded.status",
                params![page.epoch,c.rev,c.blob.id,c.status,c.op_id,serde_json::to_string(&c.blob)?])?;
            anyhow::ensure!(saved == 1, "inconsistent history revision");
        }
        tx.commit()?;
        Ok(())
    }

    /// Restore retained ciphertext as a new edit without loading the embedding model.
    pub fn restore_sync_version(
        &self,
        keys: &SessionKeys,
        op_id: Option<&str>,
        rev: Option<i64>,
        epoch: Option<&str>,
    ) -> Result<String> {
        let tx = Transaction::new_unchecked(&self.connection, TransactionBehavior::Immediate)?;
        anyhow::ensure!(
            op_id.is_none() || rev.is_none(),
            "ambiguous history selector"
        );
        let mut b = if let Some(op) = op_id {
            // A retained operation can occur in several tables. All copies must
            // identify the same envelope before one of them can authorize a write.
            let mut stmt = tx.prepare(
                "SELECT id,user,ciphertext,nonce,updated_at,deleted FROM sync_outbox WHERE op_id=?1
                 UNION SELECT id,json_extract(wire,'$.user'),json_extract(wire,'$.ciphertext'),
                    json_extract(wire,'$.nonce'),json_extract(wire,'$.updated_at'),json_extract(wire,'$.deleted')
                 FROM sync_remote_heads WHERE op_id=?1 AND wire<>''
                 UNION SELECT id,json_extract(wire,'$.user'),json_extract(wire,'$.ciphertext'),
                    json_extract(wire,'$.nonce'),json_extract(wire,'$.updated_at'),json_extract(wire,'$.deleted')
                 FROM sync_inbox WHERE op_id=?1 LIMIT 2")?;
            let mut rows = stmt.query([op])?;
            let row = rows
                .next()?
                .ok_or_else(|| anyhow::anyhow!(SyncVersionNotFound))?;
            let blob = StoredMemory {
                id: row.get(0)?,
                user: row.get(1)?,
                ciphertext: row.get(2)?,
                nonce: row.get(3)?,
                updated_at: row.get(4)?,
                deleted: row.get(5)?,
                ..StoredMemory::new_pending(String::new(), String::new())
            };
            anyhow::ensure!(rows.next()?.is_none(), "inconsistent history operation");
            blob
        } else if let Some(rev) = rev {
            let epoch = epoch.ok_or_else(|| {
                anyhow::anyhow!("restoring a remote version requires both --epoch and --rev")
            })?;
            let (id, wire): (String, String) = tx
                .query_row(
                    "SELECT id,wire FROM sync_inbox WHERE epoch=?1 AND rev=?2
                 UNION ALL SELECT id,wire FROM sync_remote_heads WHERE rev=?2 AND wire<>''
                    AND ?1=(SELECT value FROM meta WHERE key='sync_v2_epoch') LIMIT 1",
                    params![epoch, rev],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?
                .ok_or_else(|| anyhow::anyhow!(SyncVersionNotFound))?;
            let blob: StoredMemory = serde_json::from_str(&wire)?;
            anyhow::ensure!(blob.id == id, "inconsistent history identity");
            blob
        } else {
            bail!("--op-id or --rev required");
        };
        if b.ciphertext.is_empty() {
            bail!("this version has no restorable content");
        }
        if self.has_structured_records()? && tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM memories WHERE id=?1 AND deleted=1 AND content IS NULL)",
            [&b.id], |row| row.get::<_, bool>(0),
        )? {
            bail!(SyncVersionNotFound);
        }
        b.deleted = false;
        self.require_restorable(&b.id)?;
        let stamp = self.edit_stamp(&b.id)?;
        self.write_restoration(&tx, keys, &mut b, &stamp, None, None)?;
        if let (Some(epoch), Some(rev)) = (epoch, rev) {
            self.track_restoration(epoch, rev, &b.id, "restore")?;
        } else if let Some(op) = op_id {
            let active = self.meta_get("sync_v2_epoch")?;
            let conflict = tx
                .query_row(
                    "SELECT rev FROM sync_inbox WHERE epoch=?1 AND op_id=?2 AND id=?3
                 AND status IN ('conflict_saved','legacy_rejected')",
                    params![active, op, b.id],
                    |r| r.get::<_, i64>(0),
                )
                .optional()?;
            if let (Some(epoch), Some(rev)) = (active, conflict) {
                self.track_restoration(&epoch, rev, &b.id, "restore")?;
            }
        }
        tx.execute(
            "UPDATE sync_inbox SET decode_error='' WHERE decode_error='awaiting history decode'
             AND ((op_id=?1 AND id=?4) OR (epoch=?2 AND rev=?3))",
            params![op_id, epoch, rev, b.id],
        )?;
        tx.commit()?;
        Ok(b.id)
    }

    pub(in crate::transport::local) fn require_restorable(&self, id: &str) -> Result<()> {
        let pending: bool = self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM sync_outbox WHERE id=?1 AND state IN ('pending','unsealed'))
             OR EXISTS(SELECT 1 FROM memories WHERE id=?1 AND dirty=1)
             OR EXISTS(SELECT 1 FROM sync_resolution_outbox r
                JOIN sync_outbox o ON o.op_id=r.restore_op_id WHERE o.id=?1
                AND r.epoch=(SELECT value FROM meta WHERE key='sync_v2_epoch'))",
            [id], |r| r.get(0))?;
        anyhow::ensure!(
            !pending,
            "current content still has pending local changes or a queued resolution; finish sync first"
        );
        Ok(())
    }

    pub(in crate::transport::local) fn write_restoration(
        &self,
        tx: &Transaction<'_>,
        keys: &SessionKeys,
        selected: &mut StoredMemory,
        stamp: &str,
        content: Option<&str>,
        reviewed: Option<i64>,
    ) -> Result<()> {
        if self.has_structured_records()? {
            if selected.ciphertext.is_empty() {
                anyhow::ensure!(
                    selected.deleted && selected.nonce.is_empty(),
                    "invalid purge"
                );
                tx.execute(
                    "INSERT INTO memories(id,user,updated_at,deleted,dirty,kind,importance)
                    VALUES(?1,?2,?3,1,0,'','') ON CONFLICT(id) DO UPDATE SET
                    user=excluded.user,updated_at=excluded.updated_at,deleted=1",
                    params![selected.id, selected.user, stamp],
                )?;
                self.clear_record(&selected.id, false)?;
                tx.execute("UPDATE memories SET dirty=1 WHERE id=?1", [&selected.id])?;
                return self.capture_version(&selected.id, None, false, reviewed);
            }
            let mut record = crate::MemoryEngine::open_record(keys, selected)?;
            respire_protocol::metadata::validate_extra_fields(&record.payload.unknown_fields)?;
            record.updated_at = stamp.to_owned();
            record.payload.updated_at = stamp.to_owned();
            if let Some(content) = content {
                record.payload.content = content.to_owned();
            }
            super::super::structured_record::write(tx, &record, Some(true))?;
            return self.capture_version(&record.id, Some(&record.payload), false, reviewed);
        }
        let deleted = selected.deleted;
        if selected.ciphertext.is_empty() {
            selected.updated_at = stamp.to_owned();
        } else {
            crate::MemoryEngine::prepare_resolution(keys, selected, stamp, content)?;
            selected.deleted = deleted;
        }
        anyhow::ensure!(
            self.put_inner(selected, true)?,
            "restored version was not written"
        );
        Ok(())
    }
}

#[cfg(test)]
#[path = "retention_tests.rs"]
mod retention_tests;
