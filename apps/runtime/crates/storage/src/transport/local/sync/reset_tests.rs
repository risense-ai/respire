#![cfg(test)]
use super::*;
use respire_protocol::LocalRecord;
use serde_json::{json, Value};

fn fixture() -> Result<(tempfile::TempDir, LocalStore, SessionKeys, LocalRecord)> {
    let dir = tempfile::tempdir()?;
    let store = LocalStore::create_preview(&dir.path().join("reset.db"))?;
    let root = dir.path().canonicalize()?;
    let scope = super::super::StoreScope {
        installation: root.clone(),
        profile: root,
        database: store.database_path().unwrap().canonicalize()?,
        generation: uuid::Uuid::new_v4().to_string(),
        space: "parent".into(),
        owner: "local".into(),
    };
    store.install_store_scope(&scope, None)?;
    store.bind_after_pull(&scope, "account", "http://127.0.0.1:1", &Default::default())?;
    let record = LocalRecord {
        id: "entry".into(),
        user: "account".into(),
        updated_at: "2026-01-01T00:00:00Z".into(),
        deleted: false,
        payload: serde_json::from_value(
            json!({"kind":"context","tags":"","title":"offline","content":"A",
            "user":"author","updated_at":"inner","created_at":"created","computer":"fixture","project":"p"}),
        )?,
    };
    store.put_record(&record)?;
    store.begin_sync_epoch("old")?;
    Ok((dir, store, SessionKeys::from_urk([31; 32])?, record))
}

fn raw_queue(store: &LocalStore) -> Result<Vec<Value>> {
    let mut query = store.connection.prepare(
        "SELECT json_array(seq,op_id,id,parent_op_id,base_rev,state,ciphertext,nonce,hex(local_payload))
         FROM sync_outbox ORDER BY seq")?;
    let rows = query
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(|row| Ok(serde_json::from_str(&row)?))
        .collect()
}

#[test]
fn sync_reset_reconciles_missing_v1_winner_without_reuploading_rejection() -> Result<()> {
    let (_dir, store, keys, _) = fixture()?;
    store.connection.execute("DELETE FROM meta WHERE key LIKE 'sync_v2_%'", [])?;
    let seal = store.prepare_outbox_seal(&keys, store.outgoing_boundary()?)?.unwrap();
    store.commit_outbox_seal(seal)?;
    let rejected = store.outgoing()?;
    store.acknowledge_legacy(&rejected, &[false])?;
    let evidence = raw_queue(&store)?;
    assert!(store.apply_legacy(&keys, Vec::new(), 3).unwrap_err()
        .to_string().contains("V1 winner missing from refetch"));
    store.meta_set("sync_cursor", "77")?;
    store.connection.execute_batch(
        "CREATE TEMP TRIGGER abort_refetch_reset AFTER DELETE ON meta
         WHEN OLD.key GLOB 'sync_v1_refetch:*'
         BEGIN SELECT RAISE(ABORT,'refetch reset interrupted'); END;",
    )?;
    assert!(store.reset_sync_snapshot(&keys).unwrap_err().to_string().contains("refetch reset interrupted"));
    assert_eq!(raw_queue(&store)?, evidence);
    assert_eq!(store.meta_get("sync_cursor")?.as_deref(), Some("77"));
    assert_eq!(store.meta_get("sync_v1_refetch:entry")?.as_deref(), Some(rejected[0].op_id.as_str()));
    store.connection.execute_batch("DROP TRIGGER abort_refetch_reset")?;
    store.reset_sync_snapshot(&keys)?;
    store.apply_legacy(&keys, Vec::new(), 3)?;
    store.apply_legacy(&keys, Vec::new(), 4)?;
    assert_eq!(raw_queue(&store)?, evidence);
    assert!(store.outgoing()?.is_empty());
    assert_eq!(store.legacy_fetch_cursor()?, Some(4));
    assert_eq!(store.read_record("entry")?.unwrap().payload.content, "A");
    assert_eq!(store.local_history(None)?[0]["status"], "legacy_rejected");
    Ok(())
}

#[test]
fn sync_reset_failure_rolls_back_seals_lineage_and_epoch() -> Result<()> {
    let (_dir, store, keys, _) = fixture()?;
    store.meta_set("sync_cursor", "77")?;
    store.meta_set("sync_v1_refetch:entry", "old-rejected-operation")?;
    let before = raw_queue(&store)?;
    let revision = store.memory_revision()?;
    store.connection.execute_batch(
        "CREATE TEMP TRIGGER abort_reset BEFORE INSERT ON sync_outbox
         BEGIN SELECT RAISE(ABORT,'reset replacement interrupted'); END;",
    )?;
    let error = store.reset_sync_snapshot(&keys).unwrap_err();
    assert!(
        error.to_string().contains("reset replacement interrupted"),
        "{error:#}"
    );
    assert_eq!(raw_queue(&store)?, before);
    assert_eq!(store.meta_get("sync_v2_epoch")?.as_deref(), Some("old"));
    assert_eq!(store.meta_get("sync_cursor")?.as_deref(), Some("77"));
    assert_eq!(store.meta_get("sync_v1_refetch:entry")?.as_deref(), Some("old-rejected-operation"));
    assert_eq!(store.memory_revision()?, revision);
    store.connection.execute_batch("DROP TRIGGER abort_reset")?;
    store.reset_sync_snapshot(&keys)?;
    assert_eq!(store.meta_get("sync_cursor")?, None);
    assert_eq!(store.meta_get("sync_v1_refetch:entry")?, None);
    assert_eq!(store.outgoing()?.len(), 1);
    Ok(())
}

#[test]
fn sync_reset_accepts_lower_v1_cursor_and_retains_remote_ciphertext_evidence() -> Result<()> {
    let (_dir, store, keys, mut record) = fixture()?;
    record.id = "remote".into();
    record.payload.content = "remote evidence must survive reset".into();
    let blob = crate::MemoryEngine::seal_record(&keys, record)?;
    let page = Page {
        epoch: "old".into(), cursor: 77, until: 77, has_more: false, total: 1, alive: 1,
        changes: vec![Change { rev: 77, blob, status: "applied".into(), op_id: Some("remote-op".into()) }],
    };
    store.apply_page(&keys, &page, false)?;
    store.meta_set("sync_cursor", "77")?;
    let evidence = || -> Result<(String, Option<String>, String)> {
        Ok(store.connection.query_row(
            "SELECT wire,op_id,decode_error FROM sync_inbox WHERE epoch='old' AND rev=77",
            [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?)
    };
    let original = evidence()?;
    assert_eq!(original.0, serde_json::to_string(&page.changes[0].blob)?);
    let body = serde_json::to_value(store.read_record("remote")?.unwrap().payload)?;
    store.reset_sync_snapshot(&keys)?;
    assert_eq!(store.legacy_fetch_cursor()?, None);
    assert_eq!(evidence()?, original);
    assert_eq!(serde_json::to_value(store.read_record("remote")?.unwrap().payload)?, body);
    store.apply_legacy(&keys, Vec::new(), 3)?;
    assert_eq!(store.legacy_fetch_cursor()?, Some(3));
    assert_eq!(evidence()?, original);
    assert_eq!(serde_json::to_value(store.read_record("remote")?.unwrap().payload)?, body);
    Ok(())
}

#[test]
fn sync_reset_preserves_sealed_bytes_and_ignores_old_seals_and_receipts() -> Result<()> {
    let (dir, store, keys, mut record) = fixture()?;
    store.commit_outbox_seal(store.prepare_outbox_seal(&keys, i64::MAX)?.unwrap())?;
    let sent = store.outgoing()?;
    let boundary = store.outgoing_boundary()?;
    record.payload.content = "B".into();
    store.put_record(&record)?;
    let old_queue = raw_queue(&store)?;
    let delayed = store.prepare_outbox_seal(&keys, i64::MAX)?.unwrap();
    store.reset_sync_snapshot(&keys)?;
    store.commit_outbox_seal(delayed)?;
    assert!(store.outgoing_through(boundary)?.is_empty());
    let replacements = store.outgoing()?;
    assert_eq!(replacements.len(), 2);
    assert_eq!(
        serde_json::to_value(&replacements[0].blob)?,
        serde_json::to_value(&sent[0].blob)?
    );
    for (index, operation) in replacements.iter().enumerate() {
        assert_eq!(operation.base_rev, None);
        assert_eq!(
            crate::MemoryEngine::open(&keys, &operation.blob)?.content,
            ["A", "B"][index]
        );
        assert!(old_queue.iter().all(|old| old[1] != operation.op_id));
    }
    assert_eq!(
        replacements[1].parent_op_id.as_ref(),
        Some(&replacements[0].op_id)
    );
    let archived = raw_queue(&store)?;
    for (old, archived) in old_queue.iter().zip(&archived) {
        assert_eq!(
            &old.as_array().unwrap()[..5],
            &archived.as_array().unwrap()[..5]
        );
        assert!(archived[5].as_str().unwrap().starts_with("rebased:"));
    }
    assert_eq!(
        store.acknowledge(
            &sent,
            &[Receipt {
                op_id: sent[0].op_id.clone(),
                status: "applied".into(),
                stored_rev: 2,
                head_rev: 2,
            }],
            false
        )?,
        0
    );
    drop(store);
    let reopened = LocalStore::open_existing(&dir.path().join("reset.db"))?;
    assert_eq!(
        serde_json::to_value(reopened.outgoing()?)?,
        serde_json::to_value(replacements)?
    );
    Ok(())
}

#[test]
fn sync_reset_serializes_concurrent_capture_without_extending_old_boundary() -> Result<()> {
    use std::sync::mpsc;
    use std::time::Duration;
    let (_dir, store, keys, mut record) = fixture()?;
    let boundary = store.outgoing_boundary()?;
    let other = LocalStore::open_existing(&store.database_path().unwrap())?;
    other.connection.busy_timeout(Duration::ZERO)?;
    let (start, started) = mpsc::channel();
    let (tried, attempt) = mpsc::channel();
    let (finish, finished) = mpsc::channel();
    let writer = std::thread::spawn(move || -> Result<()> {
        started.recv_timeout(Duration::from_secs(10))?;
        record.payload.content = "concurrent".into();
        let result = other.put_record(&record);
        tried.send(result.as_ref().is_err_and(super::super::is_sqlite_busy))?;
        finished.recv_timeout(Duration::from_secs(10))?;
        other.put_record(&record)
    });
    store.connection.create_scalar_function(
        "contend_reset",
        0,
        rusqlite::functions::FunctionFlags::SQLITE_UTF8,
        move |_| {
            start
                .send(())
                .map_err(|e| rusqlite::Error::UserFunctionError(Box::new(e)))?;
            let blocked = attempt
                .recv_timeout(Duration::from_secs(10))
                .map_err(|e| rusqlite::Error::UserFunctionError(Box::new(e)))?;
            Ok(blocked)
        },
    )?;
    store.connection.execute_batch(
        "CREATE TEMP TRIGGER contend_reset AFTER UPDATE OF state ON sync_outbox
         WHEN OLD.state='unsealed' AND NEW.state='pending'
         BEGIN SELECT CASE WHEN contend_reset()=0 THEN RAISE(ABORT,'concurrent capture escaped reset') END; END;")?;
    let reset = store.reset_sync_snapshot(&keys);
    let _ = finish.send(());
    let captured = writer
        .join()
        .map_err(|_| anyhow::anyhow!("capture thread panicked"))?;
    reset?;
    captured?;
    assert!(store.outgoing_through(boundary)?.is_empty());
    let queue = raw_queue(&store)?;
    assert_eq!(queue.len(), 3);
    assert_eq!(queue[2][5], "unsealed");
    assert_eq!(queue[2][3], queue[1][1]);
    assert_eq!(
        store.read_record("entry")?.unwrap().payload.content,
        "concurrent"
    );
    Ok(())
}
