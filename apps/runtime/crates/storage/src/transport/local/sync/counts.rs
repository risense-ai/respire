use super::*;

const CONFLICT_COUNT_SQL: &str = "SELECT
    (SELECT count(*) FROM sync_inbox i
     WHERE i.epoch=(SELECT value FROM meta WHERE key='sync_v2_epoch')
       AND i.status IN ('conflict_saved','legacy_rejected')
       AND NOT EXISTS(SELECT 1 FROM sync_resolutions r WHERE r.epoch=i.epoch AND r.conflict_rev=i.rev))
    + (SELECT count(*) FROM sync_conflict_analysis a CROSS JOIN sync_inbox i
       ON i.epoch=a.epoch AND i.rev=a.rev
       WHERE a.reason='incoming_compatibility_field_loss'
         AND a.epoch GLOB 'local:compatibility:*'
         AND a.epoch IS NOT (SELECT value FROM meta WHERE key='sync_v2_epoch')
         AND i.status='conflict_saved'
         AND NOT EXISTS(SELECT 1 FROM sync_resolutions r WHERE r.epoch=a.epoch AND r.conflict_rev=a.rev))";

impl LocalStore {
    /// Counts have distinct meanings: transport completion is not content equality.
    pub fn sync_counts(&self) -> Result<(i64, i64, i64)> {
        Ok((
            self.connection.query_row(
                "SELECT count(*) FROM sync_outbox WHERE state IN ('pending','unsealed')",
                [],
                |r| r.get(0),
            )?,
            self.connection
                .query_row(CONFLICT_COUNT_SQL, [], |r| r.get(0))?,
            self.connection.query_row(
                "SELECT count(*) FROM sync_inbox WHERE decode_error<>'' AND decode_error<>?1",
                [HISTORY_STAGED],
                |r| r.get(0),
            )?,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn audit17c_staged_history_is_not_a_decode_failure_and_stays_retained() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = LocalStore::create_preview(&dir.path().join("counts.db"))?;
        store.begin_sync_epoch("server")?;
        store.meta_set("sync_v2_cursor", "9")?;
        store.cache_history(&Page {
            epoch: "server".into(), cursor: 1, until: 1, has_more: false, total: 1, alive: 1,
            changes: vec![Change {rev: 1, status: "applied".into(), op_id: None,
                blob: StoredMemory::new_pending("staged".into(), "routing".into())}],
        })?;
        assert_eq!(store.sync_counts()?.2, 0, "History not yet decoded is not a decode failure");
        store.connection.execute_batch(
            "INSERT INTO sync_inbox(epoch,rev,id,status,wire,decode_error) VALUES
             ('server',2,'bad','applied','{}','authenticated payload failed'),
             ('server',3,'similar','applied','{}','awaiting history decode: actual failure');"
        )?;
        assert_eq!(store.sync_counts()?.2, 2, "Exclude only the exact staging marker");
        store.maintain_sync_storage()?;
        assert_eq!(store.connection.query_row(
            "SELECT decode_error FROM sync_inbox WHERE epoch='server' AND rev=1", [],
            |row| row.get::<_, String>(0),
        )?, "awaiting history decode");
        assert_eq!(store.meta_get("sync_v2_cursor")?.as_deref(), Some("9"));
        assert_eq!(store.sync_counts()?.2, 2);
        Ok(())
    }

    #[test]
    fn compatibility_counts_keep_inbox_and_analysis_epoch_searches() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = LocalStore::create_preview(&dir.path().join("counts.db"))?;
        store.begin_sync_epoch("server")?;
        store.connection.execute_batch(
            "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM n WHERE x<10000)
             INSERT INTO sync_inbox(epoch,rev,id,status,wire) SELECT 'old',x,'old','applied','{}' FROM n;
             INSERT INTO sync_conflict_analysis(epoch,rev,kind,head_rev,reason)
               SELECT 'old',rev,'conflict',0,'concurrent_distinct_content' FROM sync_inbox WHERE epoch='old';
             INSERT INTO sync_inbox(epoch,rev,id,status,wire) VALUES
               ('server',1,'remote','conflict_saved','{}'),('local:compatibility:one',1,'local','conflict_saved','{}');
             INSERT INTO sync_conflict_analysis VALUES
               ('local:compatibility:one',1,'needs_review',0,'incoming_compatibility_field_loss');"
        )?;
        assert_eq!(store.sync_counts()?.1, 2);
        let mut statement = store
            .connection
            .prepare(&format!("EXPLAIN QUERY PLAN {CONFLICT_COUNT_SQL}"))?;
        let plan = statement
            .query_map([], |row| row.get::<_, String>(3))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        eprintln!("compatibility conflict count plan: {plan:?}");
        assert!(
            !plan
                .iter()
                .any(|step| step.starts_with("SCAN i") || step.starts_with("SCAN a")),
            "{plan:?}"
        );
        assert!(
            plan.iter()
                .any(|step| step.contains("SEARCH i") && step.contains("epoch=?")),
            "{plan:?}"
        );
        assert!(
            plan.iter().any(|step| step.contains("SEARCH a")
                && step.contains("epoch>?")
                && step.contains("epoch<?")),
            "{plan:?}"
        );
        Ok(())
    }
}
