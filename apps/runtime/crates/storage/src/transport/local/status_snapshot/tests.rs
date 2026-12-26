use super::*;
static QUERIES: AtomicU64 = AtomicU64::new(0);

#[test]
fn snapshots_refresh_after_commits_and_reads_execute_zero_sql() -> Result<()> {
    const CHILD: &str = "RESPIRE_TEST_STATUS_SNAPSHOT";
    if std::env::var_os(CHILD).is_none() {
        let root = tempfile::tempdir()?;
        let output = std::process::Command::new(std::env::current_exe()?)
            .args(["--exact", "transport::local::status_snapshot::tests::snapshots_refresh_after_commits_and_reads_execute_zero_sql", "--nocapture"])
            .env(CHILD, "1").env("RSRS_DATA_DIR", root.path()).output()?;
        anyhow::ensure!(output.status.success(), "snapshot child: {} {}",
            String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
        return Ok(());
    }
    let root = tempfile::tempdir_in(".")?;
    let path = root.path().join("onememory.db");
    let mut store = LocalStore::open(&path)?;
    let other_path = root.path().join("other.db");
    let other = LocalStore::open(&other_path)?;
    other.refresh_status_snapshot()?;
    assert!(cached_status_snapshot(&path).is_none());
    store.put_inner(&super::super::tests::sample("one"), true)?;
    let first = store.refresh_status_snapshot()?;
    assert_eq!((first.local_total, first.local_alive, first.pending), (1, 1, 1));
    assert!(cached_status_snapshot(&path).is_some());
    assert_eq!(cached_status_snapshot(&path.canonicalize()?).map(|s| s.local_total), Some(1));
    let writer = LocalStore::open_existing(&path)?;
    writer.put_inner(&super::super::tests::sample("two"), true)?;
    assert!(cached_status_snapshot(&path).is_none());
    assert!(cached_status_snapshot(&other_path).is_some(), "other databases retain valid counts");
    let second = store.refresh_status_snapshot()?;
    assert_eq!((second.local_total, second.local_alive, second.pending), (2, 2, 2));
    let epoch = status_snapshot_epoch();
    store.connection.execute_batch("BEGIN;")?;
    store.put_inner(&super::super::tests::sample("rolled-back"), true)?;
    store.connection.execute_batch("ROLLBACK;")?;
    assert_eq!(status_snapshot_epoch(), epoch);
    assert_eq!(cached_status_snapshot(&path).map(|s| s.local_total), Some(2));
    store.connection.execute("INSERT INTO query_log(id,ts_unix,ts,query) VALUES(1,1,'fixture','query')", [])?;
    store.connection.execute("INSERT INTO query_feedback(query_log_id,memory_id,good,source,marked_at,revision) VALUES(1,'one',1,'model',1,1)", [])?;
    assert_eq!(status_snapshot_epoch(), epoch, "query log and feedback do not dirty catalog counts");
    assert!(cached_status_snapshot(&path).is_some());
    store.connection.trace(Some(|_| { QUERIES.fetch_add(1, Ordering::Relaxed); }));
    store.refresh_status_snapshot()?;
    for _ in 0..100 {
        assert_eq!(cached_status_snapshot(&path).map(|s| s.local_alive), Some(2));
    }
    assert_eq!(QUERIES.load(Ordering::Relaxed), 0);
    let captured_before_commit = store.refresh_status_snapshot()?;
    std::thread::scope(|scope| -> Result<()> {
        scope.spawn(|| -> Result<()> {
            let writer = LocalStore::open_existing(&path)?;
            writer.put_inner(&super::super::tests::sample("three"), true)?;
            Ok(())
        }).join().map_err(|_| anyhow::anyhow!("fixture writer panicked"))??;
        // Resume the production publication boundary after the other connection commits.
        assert!(publish(path.canonicalize()?, captured_before_commit).is_err());
        Ok(())
    })?;
    assert!(cached_status_snapshot(&path).is_none(), "stale counts cannot be reinserted");
    assert!(cached_status_snapshot(&other_path).is_some());
    assert_eq!(QUERIES.load(Ordering::Relaxed), 0);
    store.connection.trace(None);
    assert_eq!(store.refresh_status_snapshot()?.local_total, 3);
    invalidate_status_snapshot();
    assert!(cached_status_snapshot(&path).is_none());
    assert!(cached_status_snapshot(&other_path).is_none());
    Ok(())
}
