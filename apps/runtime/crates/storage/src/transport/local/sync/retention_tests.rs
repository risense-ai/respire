#![cfg(test)]

use super::*;

fn fixture(path: &std::path::Path) -> Result<LocalStore> {
    let store = LocalStore::create_preview(path)?;
    store.begin_sync_epoch("e")?;
    Ok(store)
}

fn retained(store: &LocalStore) -> Result<Vec<String>> {
    let mut stmt = store.connection.prepare(
        "SELECT op_id FROM sync_outbox UNION ALL SELECT op_id FROM sync_inbox ORDER BY 1",
    )?;
    let rows = stmt.query_map([], |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

#[test]
fn equal_versions_release_only_after_the_last_reference() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("retention.db");
    let store = fixture(&path)?;
    store.connection.execute_batch(
        "INSERT INTO sync_outbox(op_id,id,user,ciphertext,nonce,updated_at,deleted,state) VALUES
         ('candidate','x','u','same','n','t',0,'conflict_saved'),
         ('restore','x','u','same','n','t',0,'applied'),
         ('other','x','u','same','n','t',0,'applied');
         INSERT INTO sync_inbox(epoch,rev,id,status,op_id,wire) VALUES
         ('e',1,'x','conflict_saved','candidate','{}'),
         ('e',2,'x','applied','inspected','{}');
         INSERT INTO sync_recovery_intents VALUES('e',1,2,'restore');
         INSERT INTO sync_resolution_outbox VALUES('e',1,'take_incoming',0,'restore');",
    )?;
    store.maintain_sync_storage()?;
    let pinned = ["candidate", "candidate", "inspected", "restore"];
    assert_eq!(retained(&store)?, pinned);
    store
        .connection
        .execute("DELETE FROM sync_resolution_outbox", [])?;
    drop(store);
    let store = LocalStore::open_existing(&path)?;
    store.maintain_sync_storage()?;
    assert_eq!(retained(&store)?, pinned);
    store.connection.execute_batch(
        "INSERT INTO sync_resolutions VALUES('e',1,1,'x','take_incoming',3,'restore','now');
         INSERT INTO sync_resolution_outbox VALUES('e',4,'restore',0,'restore');",
    )?;
    store.maintain_sync_storage()?;
    assert_eq!(retained(&store)?, ["restore"]);
    store
        .connection
        .execute("DELETE FROM sync_resolution_outbox", [])?;
    store.maintain_sync_storage()?;
    assert!(retained(&store)?.is_empty());
    Ok(())
}

#[test]
fn reset_archive_requires_the_same_operation_and_readable_wire() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = fixture(&dir.path().join("reset.db"))?;
    store.connection.execute_batch(
        "INSERT INTO sync_remote_heads(id,rev,wire,op_id) VALUES('x',5,'{}','winner');
         INSERT INTO sync_inbox(epoch,rev,id,status,wire,op_id,decode_error) VALUES
         ('old',1,'x','reset_saved','{}','distinct',''),
         ('old',2,'x','reset_saved','{}','winner',''),
         ('old',3,'x','reset_saved','{}','winner','invalid');",
    )?;
    store.maintain_sync_storage()?;
    assert_eq!(retained(&store)?, ["distinct", "winner"]);
    assert_eq!(store.sync_history(Some("x"))?.len(), 3);
    Ok(())
}

#[test]
fn local_and_received_purge_do_not_echo_or_restore_retained_content() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("purge.db");
    let store = fixture(&path)?;
    let keys = SessionKeys::from_urk([29; 32])?;
    let root = dir.path().canonicalize()?;
    store.install_store_scope(&crate::transport::local::StoreScope {
        installation: root.clone(), profile: root, database: path.canonicalize()?,
        owner: "u".into(), generation: "one".into(), space: "parent".into(),
    }, Some("synthetic"))?;
    for id in ["local", "remote"] {
        let record = respire_protocol::LocalRecord {
            id: id.into(),
            user: "u".into(),
            updated_at: "2020-01-01T00:00:00Z".into(),
            deleted: id == "remote",
            payload: serde_json::from_value(serde_json::json!({
                "title":"title", "content":"private", "kind":"context", "user":"u",
                "updated_at":"t", "created_at":"t", "tags":"", "computer":"", "project":""
            }))?,
        };
        super::super::super::structured_record::write(&store.connection, &record, Some(false))?;
    }
    store.connection.execute_batch(
        "INSERT INTO sync_base VALUES('local',7);
         INSERT INTO sync_outbox(op_id,id,user,ciphertext,nonce,updated_at,deleted,state)
         VALUES('evidence','local','u','original','n','t',0,'conflict_saved');
         CREATE TEMP TRIGGER reject_purge BEFORE INSERT ON sync_outbox
         BEGIN SELECT RAISE(ABORT,'injected'); END;",
    )?;
    assert!(store.purge_memory_exact("local").is_err());
    assert_eq!(
        store.read_record("local")?.unwrap().payload.content,
        "private"
    );
    store
        .connection
        .execute_batch("DROP TRIGGER reject_purge")?;
    assert!(store.purge_memory_exact("local")?);
    assert!(store.purge_memory_exact("local")?);
    store.purge_content("remote")?;
    assert!(store.purge_memory_exact("remote")?);
    let sent = store.outgoing()?;
    assert_eq!(sent.len(), 1);
    let purge = &sent[0];
    assert_eq!(purge.base_rev, Some(7));
    assert_eq!(purge.blob.id, "local");
    assert!(purge.blob.deleted && purge.blob.ciphertext.is_empty() && purge.blob.nonce.is_empty());
    store.acknowledge(
        &sent,
        &[Receipt {
            op_id: purge.op_id.clone(),
            status: "applied".into(),
            stored_rev: 8,
            head_rev: 8,
        }],
        false,
    )?;
    store.purge_content("local")?;
    store.maintain_sync_storage()?;
    drop(store);
    let store = LocalStore::open_existing(&path)?;
    assert!(store.read_record("local")?.is_none());
    assert!(store.read_record("remote")?.is_none());
    let error = store
        .restore_sync_version(&keys, Some("evidence"), None, None)
        .unwrap_err();
    assert!(error.is::<SyncVersionNotFound>());
    assert_eq!(retained(&store)?, ["evidence"]);
    assert!(store.outgoing()?.is_empty());
    Ok(())
}

#[test]
fn restore_and_remote_deletion_track_their_own_operations() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = fixture(&dir.path().join("resolution.db"))?;
    store.meta_set("sync_v2_resolution_support", "1")?;
    let keys = SessionKeys::from_urk([41; 32])?;
    let record = respire_protocol::LocalRecord {
        id: "x".into(),
        user: "u".into(),
        updated_at: "2020-01-01T00:00:00Z".into(),
        deleted: false,
        payload: serde_json::from_value(serde_json::json!({
            "title":"title", "content":"original", "kind":"Context", "user":"u",
            "updated_at":"t", "created_at":"t", "tags":"", "computer":"", "project":""
        }))?,
    };
    let original = crate::MemoryEngine::seal_record(&keys, record)?;
    let mut deleted = StoredMemory::new_pending("x".into(), "u".into());
    deleted.deleted = true;
    deleted.updated_at = "2020-01-02T00:00:00Z".into();
    store.connection.execute(
        "INSERT INTO sync_inbox(epoch,rev,id,status,op_id,wire) VALUES
         ('e',1,'x','conflict_saved','original',?1),('e',2,'x','conflict_saved','delete',?2)",
        params![
            serde_json::to_string(&original)?,
            serde_json::to_string(&deleted)?
        ],
    )?;
    assert!(store
        .restore_sync_version(&keys, Some("original"), Some(2), Some("e"))
        .is_err());
    assert!(store.outgoing()?.is_empty());
    store.restore_sync_version(&keys, Some("original"), None, None)?;
    assert_eq!(store.read_record("x")?.unwrap().payload.content, "original");
    let candidate = store.prepare_outbox_seal(&keys, store.outgoing_boundary()?)?.unwrap();
    store.commit_outbox_seal(candidate)?;
    let sent = store.outgoing()?;
    assert_eq!(sent.len(), 1);
    store.acknowledge(
        &sent,
        &[Receipt {
            op_id: sent[0].op_id.clone(),
            status: "applied".into(),
            stored_rev: 3,
            head_rev: 3,
        }],
        false,
    )?;
    store.maintain_sync_storage()?;
    assert_eq!(
        store.outgoing_resolutions()?[0].restore_op_id.as_ref(),
        Some(&sent[0].op_id)
    );
    store.connection.execute(
        "INSERT INTO sync_remote_heads(id,rev,wire,op_id) VALUES('x',3,?1,?2)",
        params![serde_json::to_string(&sent[0].blob)?, sent[0].op_id],
    )?;
    store.connection.execute_batch(
        "INSERT INTO sync_base VALUES('x',3);
         DELETE FROM sync_resolution_outbox WHERE conflict_rev=1;",
    )?;
    store.queue_conflict_resolution(&keys, "e", 2, 3, "take_incoming", None)?;
    let purge = store.outgoing()?;
    assert_eq!(purge.len(), 1);
    assert_ne!(purge[0].op_id, sent[0].op_id);
    assert!(purge[0].blob.deleted && purge[0].blob.ciphertext.is_empty());
    assert!(store.read_record("x")?.is_none());
    Ok(())
}

#[test]
fn another_epoch_cannot_release_an_unresolved_operation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = fixture(&dir.path().join("epoch.db"))?;
    store.connection.execute_batch(
        "INSERT INTO sync_outbox(op_id,id,user,ciphertext,nonce,updated_at,deleted,state)
         VALUES('op','x','u','original','n','t',0,'conflict_saved');
         INSERT INTO sync_inbox(epoch,rev,id,status,wire,op_id) VALUES
         ('old',1,'x','conflict_saved','{}','op'),('e',1,'x','conflict_saved','{}','op');
         INSERT INTO sync_resolutions VALUES('old',1,1,'x','keep_current',2,NULL,'then');",
    )?;
    store.maintain_sync_storage()?;
    assert_eq!(retained(&store)?, ["op", "op", "op"]);
    store.connection.execute(
        "INSERT INTO sync_resolutions VALUES('e',1,1,'x','keep_current',2,NULL,'now')",
        [],
    )?;
    store.maintain_sync_storage()?;
    assert!(retained(&store)?.is_empty());
    Ok(())
}
