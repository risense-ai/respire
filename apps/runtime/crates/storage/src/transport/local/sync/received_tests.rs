#![cfg(test)]

use super::*;
use serde_json::json;

#[path = "compatibility_tests.rs"]
mod compatibility;

fn fixture(path: &std::path::Path) -> Result<LocalStore> {
    let store = LocalStore::create_preview(path)?;
    let root = path.parent().unwrap().canonicalize()?;
    store.install_store_scope(&crate::transport::local::StoreScope {
        installation: root.clone(), profile: root, database: path.canonicalize()?,
        owner: "routing".into(), generation: "one".into(), space: "parent".into(),
    }, Some("synthetic"))?;
    store.begin_sync_epoch("preview")?;
    Ok(store)
}

fn record(content: &str) -> Result<LocalRecord> {
    Ok(LocalRecord {
        id: "entry".into(),
        user: "routing".into(),
        deleted: false,
        updated_at: "2026-10-01T00:00:00Z".into(),
        payload: serde_json::from_value(json!({
            "kind":"context", "importance":"trivial", "title":"track", "content":content,
            "tags":"a, b", "user":"author", "computer":"test", "project":"sync",
            "created_at":"created", "updated_at":"inner", "parent_id":"parent",
            "emotion":0.25
        }))?,
    })
}

fn page(rev: i64, blob: StoredMemory) -> Page {
    Page {
        epoch: "preview".into(),
        cursor: rev,
        until: rev,
        has_more: false,
        total: 1,
        alive: 1,
        changes: vec![Change {
            rev,
            blob,
            status: "applied".into(),
            op_id: Some(format!("op-{rev}")),
        }],
    }
}

fn number(store: &LocalStore, sql: &str) -> Result<i64> {
    Ok(store.connection.query_row(sql, [], |row| row.get(0))?)
}

#[test]
fn audit17c_replay_skips_processed_non_applied_events_after_real_retirement() -> Result<()> {
    for status in ["conflict_saved", "legacy_rejected"] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("preview.db");
        let store = fixture(&path)?;
        let keys = SessionKeys::from_urk([41; 32])?;
        let mut first = page(1, MemoryEngine::seal_record(&keys, record("retained history")?)?);
        first.changes[0].status = status.into();
        store.apply_page(&keys, &first, false)?;
        store.connection.execute(
            "INSERT INTO sync_resolutions(epoch,conflict_rev,seq,id,action,head_rev,restore_op_id,processed_at)
             VALUES('preview',1,1,'entry','keep_current',0,NULL,'synthetic')", [],
        )?;
        store.maintain_sync_storage()?;
        assert_eq!(number(&store, "SELECT count(*) FROM sync_inbox")?, 0);
        assert_eq!(number(&store, "SELECT count(*) FROM sync_remote_heads")?, 0);
        let cursor = store.meta_get("sync_v2_cursor")?;
        let revision = store.memory_revision()?;
        assert_eq!(store.apply_page(&keys, &first, false)?, 0);
        assert_eq!(store.meta_get("sync_v2_cursor")?, cursor);
        assert_eq!(store.memory_revision()?, revision);
        assert_eq!(number(&store, "SELECT count(*) FROM sync_inbox")?, 0);
        assert!(store.read_record("entry")?.is_none());
    }
    Ok(())
}

#[test]
fn audit17c_replay_still_rejects_mismatched_retained_evidence_and_read_failures() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = fixture(&dir.path().join("preview.db"))?;
    let keys = SessionKeys::from_urk([42; 32])?;
    let first = page(1, MemoryEngine::seal_record(&keys, record("original")?)?);
    store.apply_page(&keys, &first, false)?;
    let revision = store.memory_revision()?;
    let mut changed = first.clone();
    changed.changes[0].op_id = Some("different-operation".into());
    assert!(store.apply_page(&keys, &changed, false).is_err());
    changed = first.clone();
    changed.changes[0].status = "conflict_saved".into();
    assert!(store.apply_page(&keys, &changed, false).is_err());
    store.maintain_sync_storage()?;
    assert_eq!(number(&store, "SELECT count(*) FROM sync_inbox")?, 0);
    assert_eq!(number(&store, "SELECT count(*) FROM sync_remote_heads")?, 1);
    let status_replays: Vec<_> = ["conflict_saved", "legacy_rejected"]
        .into_iter()
        .map(|status| {
            let mut replay = first.clone();
            replay.changes[0].status = status.into();
            (status, store.apply_page(&keys, &replay, false).is_err())
        })
        .collect();
    assert!(status_replays.iter().all(|(_, refused)| *refused),
        "Retained head must reject both changed replay statuses: {status_replays:?}");
    changed = first.clone();
    changed.changes[0].blob.updated_at = "2026-10-02T00:00:00Z".into();
    assert!(store.apply_page(&keys, &changed, false).is_err(), "A retained head still pins exact wire");
    assert_eq!(store.memory_revision()?, revision);
    store.connection.execute_batch("DROP TABLE sync_inbox")?;
    assert!(store.apply_page(&keys, &first, false).is_err(), "Read errors cannot become missing evidence");
    Ok(())
}

#[test]
fn delayed_receipt_keeps_unsealed_child_dirty_across_restart() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("preview.db");
    let store = fixture(&path)?;
    let keys = SessionKeys::from_urk([7; 32])?;
    let initial = page(3, MemoryEngine::seal_record(&keys, record("base")?)?);
    store.apply_page(&keys, &initial, false)?;
    let send = |store: &LocalStore| -> Result<Vec<Operation>> {
        let seal = store
            .prepare_outbox_seal(&keys, store.outgoing_boundary()?)?
            .unwrap();
        store.commit_outbox_seal(seal)?;
        store.outgoing()
    };
    store.put_record(&record("A")?)?;
    let first = send(&store)?;
    store.put_record(&record("B")?)?;
    drop(store);

    let store = LocalStore::open_existing(&path)?;
    let acknowledge = |ops: &[Operation], rev| {
        assert_eq!(ops.len(), 1);
        let receipt = Receipt {
            op_id: ops[0].op_id.clone(),
            status: "applied".into(),
            stored_rev: rev,
            head_rev: rev,
        };
        store.acknowledge(ops, &[receipt], false)
    };
    assert_eq!(acknowledge(&first, 4)?, 1);
    assert_eq!(acknowledge(&first, 4)?, 0);
    store.maintain_sync_storage()?;
    assert_eq!(number(&store, "SELECT dirty FROM memories")?, 1);
    assert_eq!(number(&store, "SELECT count(*) FROM sync_outbox")?, 2);
    let second = send(&store)?;
    assert_eq!(second[0].parent_op_id.as_ref(), Some(&first[0].op_id));
    assert_eq!((first[0].base_rev, second[0].base_rev), (Some(3), Some(3)));
    assert_eq!(acknowledge(&second, 5)?, 1);
    store.maintain_sync_storage()?;
    assert_eq!(number(&store, "SELECT dirty FROM memories")?, 0);
    assert_eq!(number(&store, "SELECT count(*) FROM sync_outbox")?, 0);
    assert_eq!(store.read_record("entry")?.unwrap().payload.content, "B");
    Ok(())
}

#[test]
fn authenticated_page_replay_and_corrupt_head_survive_restart() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("preview.db");
    let store = fixture(&path)?;
    let keys = SessionKeys::from_urk([7; 32])?;
    let mut expected = record("visible")?;
    expected
        .payload
        .unknown_fields
        .insert("future".into(), json!({"nested":[null,2]}));
    let mut good = StoredMemory::new_pending(expected.id, expected.user);
    good.updated_at = expected.updated_at;
    (good.nonce, good.ciphertext) =
        keys.encrypt_content(&serde_json::to_string(&expected.payload)?)?;
    let first = page(1, good.clone());
    let mut stale = first.clone();
    stale.epoch = "old".into();
    assert!(store.apply_page(&keys, &stale, false).is_err());
    assert!(store.meta_get("sync_v2_cursor")?.is_none());
    assert!(store.sync_history(None)?.is_empty());
    store.apply_page(&keys, &first, false)?;
    let revision = store.memory_revision()?;
    store.apply_page(&keys, &first, false)?;
    assert_eq!(store.memory_revision()?, revision);
    let mut corrupt = good;
    corrupt.ciphertext.push_str("00");
    corrupt.embedding_enc = "opaque-vector".into();
    let wire = serde_json::to_string(&corrupt)?;
    store.apply_page(&keys, &page(2, corrupt), false)?;
    store.maintain_sync_storage()?;
    drop(store);
    let store = LocalStore::open_existing(&path)?;
    let visible = store.read_record("entry")?.unwrap();
    assert_eq!(visible.user, "routing");
    assert_eq!(
        serde_json::to_value(visible.payload)?,
        serde_json::to_value(expected.payload)?
    );
    assert_eq!(store.meta_get("sync_v2_cursor")?.as_deref(), Some("2"));
    assert_eq!(number(&store, "SELECT rev FROM sync_base")?, 1);
    assert_eq!(number(&store, "SELECT count(*) FROM sync_outbox")?, 0);
    assert!(store.connection.query_row(
        "SELECT i.wire=?1 AND h.wire=i.wire AND i.decode_error='payload authentication failed'
         AND h.decode_error=i.decode_error AND i.rev=2 AND i.op_id='op-2'
         FROM sync_inbox i JOIN sync_remote_heads h USING(id,rev)",
        [wire],
        |row| row.get::<_, bool>(0)
    )?);
    Ok(())
}

#[test]
fn late_snapshot_abort_rolls_back_visible_and_recovery_state() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = fixture(&dir.path().join("preview.db"))?;
    let keys = SessionKeys::from_urk([8; 32])?;
    let mut incoming = page(1, MemoryEngine::seal_record(&keys, record("valid")?)?);
    let mut bad = incoming.changes[0].clone();
    bad.rev = 2;
    bad.blob.nonce.clear();
    incoming.changes.push(bad);
    incoming.cursor = 2;
    incoming.until = 2;
    store.connection.execute_batch(
        "CREATE TEMP TRIGGER abort_page BEFORE INSERT ON meta
        WHEN NEW.key='sync_v2_snapshot_done' BEGIN SELECT raise(ABORT,'late abort'); END;",
    )?;
    assert!(store
        .apply_page(&keys, &incoming, true)
        .unwrap_err()
        .to_string()
        .contains("late abort"));
    for table in [
        "memories",
        "sync_base",
        "sync_outbox",
        "sync_inbox",
        "sync_remote_heads",
    ] {
        assert_eq!(number(&store, &format!("SELECT count(*) FROM {table}"))?, 0);
    }
    assert_eq!(
        number(
            &store,
            "SELECT count(*) FROM meta WHERE key LIKE 'sync_v2_%' AND key<>'sync_v2_epoch'"
        )?,
        0
    );
    store.connection.execute_batch("DROP TRIGGER abort_page")?;
    store.apply_page(&keys, &incoming, true)?;
    assert_eq!(
        store.read_record("entry")?.unwrap().payload.content,
        "valid"
    );
    assert_eq!(
        number(
            &store,
            "SELECT rev FROM sync_remote_heads WHERE decode_error<>''"
        )?,
        2
    );
    Ok(())
}

#[test]
fn pending_and_conflicted_diary_defer_publication_until_resolution() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = fixture(&dir.path().join("preview.db"))?;
    let keys = SessionKeys::from_urk([9; 32])?;
    super::super::super::structured_record::write(&store.connection, &record("working copy")?, Some(false))?;
    let local = MemoryEngine::seal_record(&keys, record("working copy")?)?;
    store.connection.execute(
        "INSERT INTO sync_outbox(op_id,id,user,ciphertext,nonce,updated_at,deleted)
        VALUES('local',?1,?2,?3,?4,?5,0)",
        params![
            local.id,
            local.user,
            local.ciphertext,
            local.nonce,
            local.updated_at
        ],
    )?;
    let head = page(1, MemoryEngine::seal_record(&keys, record("canonical")?)?);
    store.apply_page(&keys, &head, false)?;
    assert_eq!(number(&store, "SELECT rev FROM sync_remote_heads")?, 1);
    assert_eq!(number(&store, "SELECT count(*) FROM sync_base")?, 0);
    assert_eq!(
        store.read_record("entry")?.unwrap().payload.content,
        "working copy"
    );
    // Simulate a terminal receipt, followed by publication of the conflict event.
    store
        .connection
        .execute_batch("UPDATE sync_outbox SET state='conflict_saved';")?;
    store.materialize_received(&keys)?;
    assert_eq!(
        store.read_record("entry")?.unwrap().payload.content,
        "working copy"
    );
    assert_eq!(number(&store, "SELECT count(*) FROM sync_base")?, 0);
    let mut conflict = page(2, local);
    conflict.changes[0].status = "conflict_saved".into();
    conflict.changes[0].op_id = Some(store.connection.query_row(
        "SELECT op_id FROM sync_outbox",
        [],
        |row| row.get(0),
    )?);
    store.apply_page(&keys, &conflict, false)?;
    store.connection.execute_batch(
        "INSERT INTO sync_resolutions VALUES('preview',2,1,'entry','keep_current',1,NULL,'now')",
    )?;
    store.materialize_received(&keys)?;
    assert_eq!(
        store.read_record("entry")?.unwrap().payload.content,
        "canonical"
    );
    assert_eq!(number(&store, "SELECT rev FROM sync_base")?, 1);
    let mut empty = StoredMemory::new_pending("entry".into(), "routing".into());
    empty.deleted = true;
    store.apply_page(&keys, &page(3, empty), false)?;
    assert!(store.read_record("entry")?.is_none());
    assert_eq!(number(&store, "SELECT count(*) FROM sync_outbox")?, 1);
    Ok(())
}

#[test]
fn replay_repairs_only_the_original_wire_and_respects_unsealed_edits() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = fixture(&dir.path().join("preview.db"))?;
    let keys = SessionKeys::from_urk([5; 32])?;
    let wrong = SessionKeys::from_urk([6; 32])?;
    let first = page(1, MemoryEngine::seal_record(&keys, record("original")?)?);
    store.apply_page(&wrong, &first, false)?;
    assert!(store.read_record("entry")?.is_none());
    let substitute = page(1, MemoryEngine::seal_record(&keys, record("substitute")?)?);
    assert!(store.apply_page(&keys, &substitute, false).is_err());
    assert_eq!(
        number(
            &store,
            "SELECT count(*) FROM sync_inbox WHERE decode_error<>''"
        )?,
        1
    );
    store.apply_page(&keys, &first, false)?;
    assert_eq!(
        store.read_record("entry")?.unwrap().payload.content,
        "original"
    );
    assert_eq!(
        number(
            &store,
            "SELECT count(*) FROM sync_inbox WHERE decode_error<>''"
        )?,
        0
    );
    assert_eq!(number(&store, "SELECT count(*) FROM sync_outbox")?, 0);
    store.put_bound_record(&record("local")?)?;
    let mut empty = StoredMemory::new_pending("entry".into(), "routing".into());
    empty.deleted = true;
    store.apply_page(&keys, &page(2, empty), false)?;
    store.materialize_received(&keys)?;
    assert_eq!(
        store.read_record("entry")?.unwrap().payload.content,
        "local"
    );
    assert_eq!(number(&store, "SELECT rev FROM sync_base")?, 1);
    assert_eq!(number(&store, "SELECT rev FROM sync_remote_heads")?, 2);
    assert_eq!(
        number(
            &store,
            "SELECT count(*) FROM sync_outbox WHERE state='unsealed'"
        )?,
        1
    );
    Ok(())
}
