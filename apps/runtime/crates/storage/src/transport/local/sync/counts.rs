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
                "SELECT count(*) FROM sync_inbox WHERE decode_error<>''",
                [],
                |r| r.get(0),
            )?,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
