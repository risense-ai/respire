//! Local compatibility evidence uses existing history and resolution storage only.
use super::*;

#[cfg(test)]
#[path = "local_recovery_tests.rs"]
mod tests;

const LOCAL_HISTORY_SQL: &str =
    "SELECT i.epoch,i.rev,i.id,i.wire,r.action,q.action FROM sync_conflict_analysis a
             CROSS JOIN sync_inbox i ON i.epoch=a.epoch AND i.rev=a.rev
             LEFT JOIN sync_resolutions r ON r.epoch=i.epoch AND r.conflict_rev=i.rev
             LEFT JOIN sync_resolution_outbox q ON q.epoch=i.epoch AND q.conflict_rev=i.rev
             WHERE a.reason='incoming_compatibility_field_loss'
               AND a.epoch GLOB 'local:compatibility:*' AND a.epoch>?1
               AND (?2 IS NULL OR i.id=?2) ORDER BY a.epoch LIMIT 201";

impl LocalStore {
    /// Seek through every local original, including records outside the ordinary
    /// 200-item conflict view. The last epoch is an opaque continuation selector.
    pub fn local_compatibility_history(
        &self,
        id: Option<&str>,
        after: Option<&str>,
    ) -> Result<(Vec<serde_json::Value>, Option<String>)> {
        let mut stmt = self.connection.prepare(LOCAL_HISTORY_SQL)?;
        let mut rows = stmt
            .query_map(params![after.unwrap_or(""), id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let more = rows.len() > 200;
        rows.truncate(200);
        let next = more.then(|| rows.last().map(|row| row.0.clone())).flatten();
        let versions = rows
            .into_iter()
            .map(|(epoch, rev, id, wire, resolution, queued)| {
                Ok(
                    serde_json::json!({"epoch":epoch,"rev":rev,"id":id,"status":"conflict_saved",
                "reason":"incoming_compatibility_field_loss", "resolution":resolution,
                "queued_action":queued,"blob":serde_json::from_str::<serde_json::Value>(&wire)?}),
                )
            })
            .collect::<Result<Vec<_>>>()?;
        Ok((versions, next))
    }

    pub fn is_local_compatibility_version(&self, epoch: &str, rev: i64) -> Result<bool> {
        if !epoch.starts_with("local:compatibility:") {
            return Ok(false);
        }
        Ok(self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM sync_conflict_analysis a JOIN sync_inbox i
                ON i.epoch=a.epoch AND i.rev=a.rev WHERE a.epoch=?1 AND a.rev=?2
                AND a.reason='incoming_compatibility_field_loss' AND i.status='conflict_saved')
             OR EXISTS(SELECT 1 FROM sync_resolutions WHERE epoch=?1 AND conflict_rev=?2)",
            params![epoch, rev],
            |row| row.get(0),
        )?)
    }

    /// Explicitly accept the live head without sending a server disposition.
    /// Pending restores must finish or fail before that decision can supersede them.
    pub fn keep_local_compatibility_current(&self, epoch: &str, rev: i64) -> Result<()> {
        let tx = Transaction::new_unchecked(&self.connection, TransactionBehavior::Immediate)?;
        anyhow::ensure!(
            self.is_local_compatibility_version(epoch, rev)?,
            "local conflict not found"
        );
        if let Some(action) = self.processed_conflict_action(epoch, rev)? {
            anyhow::ensure!(
                action == "keep_current",
                "local conflict already settled by another action"
            );
            tx.commit()?;
            return Ok(());
        }
        let pending: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sync_resolution_outbox r JOIN sync_outbox o ON o.op_id=r.restore_op_id
             WHERE r.epoch=?1 AND r.conflict_rev=?2 AND o.state IN ('pending','unsealed'))",
            params![epoch,rev], |row| row.get(0),
        )?;
        anyhow::ensure!(
            !pending,
            "local restoration still pending; finish sync first"
        );
        tx.execute(
            "INSERT INTO sync_resolutions(epoch,conflict_rev,seq,id,action,head_rev,processed_at)
             SELECT epoch,rev,rev,id,'keep_current',0,?3 FROM sync_inbox WHERE epoch=?1 AND rev=?2",
            params![epoch, rev, chrono::Utc::now().to_rfc3339()],
        )?;
        tx.execute(
            "DELETE FROM sync_resolution_outbox WHERE epoch=?1 AND conflict_rev=?2",
            params![epoch, rev],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Called in the receipt transaction. Local restoration references never
    /// enter server resolution requests; only an accepted content op settles them.
    pub(super) fn complete_local_compatibility_restores(&self) -> Result<()> {
        self.connection.execute(
            "INSERT INTO sync_resolutions(epoch,conflict_rev,seq,id,action,head_rev,restore_op_id,processed_at)
             SELECT r.epoch,r.conflict_rev,r.conflict_rev,i.id,'restore',0,r.restore_op_id,?1
             FROM sync_resolution_outbox r JOIN sync_outbox o ON o.op_id=r.restore_op_id
             JOIN sync_conflict_analysis a ON a.epoch=r.epoch AND a.rev=r.conflict_rev
             JOIN sync_inbox i ON i.epoch=a.epoch AND i.rev=a.rev
             WHERE a.reason='incoming_compatibility_field_loss' AND r.action='restore'
               AND o.id=i.id AND o.state IN ('applied','legacy') ON CONFLICT DO NOTHING",
            [chrono::Utc::now().to_rfc3339()],
        )?;
        self.connection.execute(
            "DELETE FROM sync_resolution_outbox AS q WHERE EXISTS(SELECT 1 FROM sync_resolutions r
             WHERE r.epoch=q.epoch AND r.conflict_rev=q.conflict_rev AND r.action='restore'
               AND r.restore_op_id=q.restore_op_id AND r.head_rev=0)",
            [],
        )?;
        Ok(())
    }
}
