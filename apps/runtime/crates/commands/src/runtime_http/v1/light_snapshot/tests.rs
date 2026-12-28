use super::*;

#[test]
fn idle_snapshot_requires_matching_epochs_and_no_due_retry() {
    let now = Instant::now();
    let vault = uuid::Uuid::new_v4();
    let retry = now + Duration::from_secs(5);
    let snapshot = Snapshot {
        account: String::new(), profile: Default::default(), instance: uuid::Uuid::nil(),
        generation: 1, vault_epoch: vault, epoch: 2, active: None,
        spaces: HashMap::new(), retry_at: Some(retry), error: None,
    };
    assert!(snapshot.current(1, vault, 2, now));
    assert!(!snapshot.current(0, vault, 2, now));
    assert!(!snapshot.current(1, uuid::Uuid::nil(), 2, now));
    assert!(!snapshot.current(1, vault, 3, now));
    assert!(!snapshot.current(1, vault, 2, retry));
}

#[test]
fn unhealthy_inactive_space_does_not_hide_healthy_counts() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let store = LocalStore::open(&root.path().join("healthy.db"))?;
    let corrupt = root.path().join("corrupt.db");
    std::fs::write(&corrupt, b"invalid SQLite database")?;
    let mut snapshot = Snapshot { account:"fixture".to_owned(), profile:root.path().to_owned(),
        instance:uuid::Uuid::new_v4(), generation:1, vault_epoch:uuid::Uuid::new_v4(),
        epoch:local::status_snapshot_epoch(), active:Some("main".to_owned()),
        spaces:HashMap::new(), retry_at:None, error:None };
    snapshot.insert("main".to_owned(), store.refresh_status_snapshot());
    snapshot.insert("local-corrupt".to_owned(),
        LocalStore::open_existing(&corrupt).and_then(|store| store.refresh_status_snapshot()));
    assert_eq!(snapshot.counts(None)?.0, "main");
    assert_eq!(snapshot.counts(None)?.1.local_total, 0);
    assert!(snapshot.counts(Some("local-corrupt")).is_err());
    snapshot.active = Some("local-corrupt".to_owned());
    assert!(snapshot.counts(None).is_err(), "unavailable active spaces never fall back to main");
    assert_eq!(snapshot.counts(Some("main"))?.1.local_total, 0);
    assert!(snapshot.error.is_some());
    let now = Instant::now();
    snapshot.retry_at = Some(now + Duration::from_secs(5));
    for _ in 0..100 { assert!(!snapshot.refresh_due(now)); }
    assert!(snapshot.refresh_due(now + Duration::from_secs(5)));
    Ok(())
}

#[cfg(windows)]
#[path = "benchmark.rs"]
mod benchmark;
