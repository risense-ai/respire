#![cfg(test)]

use super::*;
use serde_json::{json, Value};
use std::path::Path;

fn fixture(path: &Path) -> Result<LocalStore> {
    let store = LocalStore::create_preview(path)?;
    let root = path.parent().unwrap().canonicalize()?;
    store.install_store_scope(
        &crate::transport::local::StoreScope {
            installation: root.clone(),
            profile: root,
            database: path.canonicalize()?,
            generation: uuid::Uuid::new_v4().to_string(),
            space: "fixture".into(),
            owner: "local".into(),
        },
        None,
    )?;
    Ok(store)
}

fn record() -> Result<LocalRecord> {
    Ok(LocalRecord {
        id: "entry".into(),
        user: "routing".into(),
        updated_at: "2026-01-01T00:00:00Z".into(),
        deleted: false,
        payload: serde_json::from_value(json!({
            "title":"first", "content":"a".repeat(512) + "A", "kind":"future",
            "user":"author", "updated_at":"inner", "created_at":"created",
            "tags":"a,b", "computer":"host", "project":"project", "emotion":0.25,
            "see_also":["b","a","b"], "future":{"nested":[null,2]}
        }))?,
    })
}

fn snapshots(store: &LocalStore) -> Result<Vec<Value>> {
    let mut stmt = store.connection.prepare(
        "SELECT seq,op_id,parent_op_id,base_rev,deleted,local_payload,
                id='entry' AND user='routing' AND updated_at='2026-01-01T00:00:00Z'
                AND state='unsealed' AND ciphertext='' AND nonce='' AND embedding_enc=''
         FROM sync_outbox ORDER BY seq",
    )?;
    let mut rows = stmt.query([])?;
    let mut versions = Vec::new();
    while let Some(row) = rows.next()? {
        assert!(row.get::<_, bool>(6)?);
        let payload: Value = serde_json::from_slice(row.get_ref(5)?.as_blob()?)?;
        versions.push(json!([
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<String>>(2)?,
            row.get::<_, Option<i64>>(3)?,
            row.get::<_, bool>(4)?,
            payload
        ]));
    }
    Ok(versions)
}

#[test]
fn seal_outbox_rejected_metadata_retains_original_bytes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = fixture(&dir.path().join("unsupported.db"))?;
    let edit = record()?;
    store.put_bound_record(&edit)?;
    let keys = crate::SessionKeys::from_urk([19; 32])?;
    let Err(error) = store.prepare_outbox_seal(&keys, 1) else {
        panic!("unsupported metadata must block sealing");
    };
    assert!(error.to_string().contains("unsupported_metadata"));
    let retained: Vec<u8> = store.connection.query_row(
        "SELECT local_payload FROM sync_outbox WHERE state='unsealed'",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(retained, serde_json::to_vec(&edit.payload)?);
    assert!(store.outgoing()?.is_empty());
    Ok(())
}

#[test]
fn seal_outbox_race_preserves_history_and_reversible_delete() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("race.db");
    let store = fixture(&path)?;
    let keys = crate::SessionKeys::from_urk([17; 32])?;
    let mut edit = record()?;
    edit.payload.kind = " Context ".into();
    edit.payload.unknown_fields.clear();
    store.put_bound_record(&edit)?;
    let boundary = store.outgoing_boundary()?;
    edit.payload.content = "second".into();
    edit.deleted = true;
    store.put_bound_record(&edit)?;
    let before = snapshots(&store)?;
    let history = store.local_history(Some(&edit.id))?;
    assert_eq!(history.len(), 2);
    assert_eq!(history[0]["entry"]["content"], "second");
    assert_eq!(history[0]["deleted"], true);
    assert_ne!(history[1]["entry"]["content"], "second");
    assert!(history.iter().all(|row| row.get("blob").is_none()));
    let first = store.prepare_outbox_seal(&keys, boundary)?.unwrap();
    let other = LocalStore::open_existing(&path)?;
    let second = other.prepare_outbox_seal(&keys, boundary)?.unwrap();
    store.commit_outbox_seal(first)?;
    let winner = serde_json::to_vec(&store.outgoing()?)?;
    other.commit_outbox_seal(second)?;
    assert_eq!(serde_json::to_vec(&other.outgoing()?)?, winner);
    assert!(other.prepare_outbox_seal(&keys, boundary)?.is_none());
    assert!(other
        .connection
        .execute("UPDATE sync_outbox SET nonce='replacement' WHERE seq=1", [])
        .is_err());
    let next = store.prepare_outbox_seal(&keys, 2)?.unwrap();
    store.commit_outbox_seal(next)?;
    store.connection.execute(
        "INSERT INTO sync_outbox(op_id,id,user,ciphertext,nonce,updated_at,deleted)
         VALUES('purge','cleared','routing','','','outer',1)",
        [],
    )?;
    assert!(store.prepare_outbox_seal(&keys, 3)?.is_none());
    drop(other);
    drop(store);

    let store = LocalStore::open_existing(&path)?;
    let queue = store.outgoing()?;
    assert_eq!(queue.len(), 3);
    assert!(queue[2].blob.deleted);
    assert!(queue[2].blob.ciphertext.is_empty() && queue[2].blob.nonce.is_empty());
    assert_ne!(queue[0].blob.nonce, queue[1].blob.nonce);
    assert_eq!(queue[1].parent_op_id.as_ref(), Some(&queue[0].op_id));
    for (op, expected) in queue.iter().zip(&before) {
        assert_eq!(op.op_id, expected[1]);
        assert_eq!(op.blob.deleted, expected[4]);
        assert_eq!(op.blob.user, "routing");
        let body = keys.decrypt_content(&op.blob.ciphertext, &op.blob.nonce)?;
        assert_eq!(serde_json::from_str::<Value>(&body)?, expected[5]);
    }
    assert_eq!(
        store
            .connection
            .query_row("SELECT count(local_payload) FROM sync_outbox", [], |r| r
                .get::<_, i64>(0))?,
        0
    );
    assert_eq!(
        store.local_history(Some("entry"))?[0]["blob"]["ciphertext"],
        queue[1].blob.ciphertext
    );
    assert!(store.read_record("entry")?.unwrap().deleted);
    Ok(())
}

#[test]
fn offline_chain_survives_abort_and_reopen() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("bound.db");
    let store = fixture(&path)?;
    let mut edit = record()?;
    let a = serde_json::to_value(&edit.payload)?;
    store.put_bound_record(&edit)?;
    store
        .connection
        .execute("INSERT INTO sync_base VALUES ('entry',41)", [])?;
    edit.payload.content.pop();
    edit.payload.content.push('B');
    let b = serde_json::to_value(&edit.payload)?;
    store.put_bound_record(&edit)?;
    store
        .connection
        .execute("UPDATE sync_base SET rev=42", [])?;
    edit.deleted = true;
    store.put_bound_record(&edit)?;
    store
        .connection
        .execute("UPDATE memories SET recall_count=1", [])?;
    let versions = snapshots(&store)?;
    assert_eq!(versions.len(), 3);
    let ids: Vec<_> = versions.iter().map(|row| &row[1]).collect();
    assert!(ids.iter().all(|id| id.as_str().unwrap().len() == 32));
    assert_eq!(
        versions,
        vec![
            json!([1, ids[0], null, null, false, a]),
            json!([2, ids[1], ids[0], 41, false, b]),
            json!([3, ids[2], ids[1], 42, true, b]),
        ]
    );
    let revision = store.memory_revision()?;
    store.connection.execute_batch(
        "CREATE TEMP TRIGGER abort_d AFTER INSERT ON sync_outbox BEGIN
           SELECT RAISE(ABORT,'injected D'); END;",
    )?;
    edit.deleted = false;
    edit.payload.content = "D".into();
    assert!(store
        .put_bound_record(&edit)
        .unwrap_err()
        .to_string()
        .contains("injected D"));
    assert_eq!(store.memory_revision()?, revision);
    assert!(store
        .connection
        .execute("UPDATE sync_outbox SET local_payload=x'00'", [])
        .is_err());
    assert!(store
        .connection
        .execute("UPDATE sync_outbox SET state='pending'", [])
        .is_err());
    assert!(store
        .connection
        .execute("DELETE FROM sync_outbox", [])
        .is_err());
    assert!(store.reset_sync_snapshot(&crate::SessionKeys::from_urk([19; 32])?).is_err());
    store.maintain_sync_storage()?;
    drop(store);

    let store = LocalStore::open_existing(&path)?;
    let head = store.read_record("entry")?.unwrap();
    assert!(head.deleted);
    assert_eq!(serde_json::to_value(head.payload)?, b);
    assert_eq!(snapshots(&store)?, versions);
    assert_eq!(store.sync_counts()?.0, 3);
    assert_eq!(store.outgoing_boundary()?, 3);
    assert!(store.outgoing()?.is_empty());
    assert!(store.witness_verify()?.intact);
    store.put_bound_record(&edit)?;
    let retry = snapshots(&store)?;
    assert_eq!(retry.len(), 4);
    assert_eq!(&retry[3][2], ids[2]);
    assert_eq!(retry[3][5]["content"], "D");
    Ok(())
}

#[test]
fn unbound_hundred_mib_edits_create_no_operations() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("unbound.db");
    let store = fixture(&path)?;
    let mut edit = record()?;
    const MIB: usize = 1024 * 1024;
    edit.payload.content = "x".repeat(MIB);
    for index in 0..100 {
        edit.payload
            .content
            .replace_range(MIB - 2.., &format!("{index:02}"));
        store.put_record(&edit)?;
        assert_eq!(
            store.connection.query_row::<i64, _, _>(
                "SELECT count(*) FROM sync_outbox",
                [],
                |row| row.get(0)
            )?,
            0
        );
    }
    drop(store);
    let store = LocalStore::open_existing(&path)?;
    assert_eq!(
        store.read_record("entry")?.unwrap().payload.content,
        edit.payload.content
    );
    assert!(store.all_dirty()?.is_empty());
    assert_eq!(store.sync_counts()?.0, 0);
    assert!(store.outgoing()?.is_empty());
    Ok(())
}

#[test]
fn legacy_backfill_cannot_recapture_a_structured_edit() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("converted.db");
    let store = LocalStore::open(&path)?;
    store.connection.execute(
        "INSERT INTO memories(id,dirty,ciphertext,nonce) VALUES('entry',1,'old','nonce')",
        [],
    )?;
    let original = store.outgoing()?.remove(0);
    store.install_structured_source()?;
    store.install_structured_capture()?;
    let mut edit = record()?;
    let tx = store.connection.unchecked_transaction()?;
    super::super::write(&tx, &edit, None)?;
    tx.commit()?;
    assert_eq!(store.sync_counts()?.0, 1);
    edit.payload.content.push('B');
    store.put_bound_record(&edit)?;
    assert_eq!(store.sync_counts()?.0, 2);
    store
        .connection
        .execute_batch(include_str!("../sync_schema.sql"))?;
    assert_eq!(store.sync_counts()?.0, 2);
    let sendable = store.outgoing()?;
    assert_eq!(sendable.len(), 1);
    assert_eq!(sendable[0].op_id, original.op_id);
    assert_eq!(sendable[0].blob.ciphertext, "old");
    let parent: String = store.connection.query_row(
        "SELECT parent_op_id FROM sync_outbox WHERE state='unsealed'",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(parent, original.op_id);
    Ok(())
}

#[test]
fn same_owner_and_id_do_not_share_scope_or_imply_binding() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let first = fixture(&dir.path().join("first.db"))?;
    let second = fixture(&dir.path().join("second.db"))?;
    let mut edit = record()?;
    first.put_bound_record(&edit)?;
    second.put_record(&edit)?;
    assert!(snapshots(&second)?.is_empty());
    edit.payload.title = "second".into();
    second.put_bound_record(&edit)?;
    let left = snapshots(&first)?;
    let right = snapshots(&second)?;
    assert_eq!((left.len(), right.len()), (1, 1));
    assert_ne!(left[0][1], right[0][1]);
    assert!(right[0][2].is_null());
    assert_eq!(left[0][5]["title"], "first");
    assert_eq!(right[0][5]["title"], "second");
    Ok(())
}

#[test]
fn received_link_removal_preserves_original_and_local_removal_stays_direct() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = fixture(&dir.path().join("links.db"))?;
    let mut original = record()?;
    original.payload.unknown_fields.clear();
    store.put_record(&original)?;
    let mut edit = store.read_record(&original.id)?.unwrap();
    edit.payload.see_also.remove(1);
    let keys = crate::SessionKeys::from_urk([3; 32])?;
    let tx = store.connection.unchecked_transaction()?;
    store.write_received(&keys, &edit)?;
    tx.commit()?;
    let history = store.sync_history(Some(&edit.id))?;
    assert_eq!(history.len(), 1);
    let blob: crate::StoredMemory = serde_json::from_value(history[0]["blob"].clone())?;
    let saved: Value = serde_json::from_str(&keys.decrypt_content(&blob.ciphertext, &blob.nonce)?)?;
    assert_eq!(saved["see_also"], json!(original.payload.see_also));
    edit.payload.see_also.clear();
    store.put_record(&edit)?;
    assert!(store.read_record(&edit.id)?.unwrap().payload.see_also.is_empty());
    Ok(())
}

#[test]
fn explicit_purge_captures_tombstone_after_pending_edits() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("purge.db");
    let store = fixture(&path)?;
    let receipt: Value = serde_json::from_str(&store.meta_get(crate::transport::local::store_scope::KEY)?.unwrap())?;
    let scope = serde_json::from_value(receipt["scope"].clone())?;
    store.bind_after_pull(&scope, "local", "https://fixture.invalid", &std::collections::HashSet::new())?;
    let edit = record()?;
    store.put_bound_record(&edit)?;
    assert!(store.purge_memory_exact(&edit.id)?);
    assert!(store.read_record(&edit.id)?.is_none());
    let versions = store.sync_history(Some(&edit.id))?;
    assert_eq!(versions.len(), 2);
    assert_eq!(versions[0]["blob"]["deleted"], true);
    assert_eq!(versions[0]["blob"]["ciphertext"], "");
    assert_eq!(versions[1]["status"], "unsealed");
    assert!(store.purge_memory_exact(&edit.id)?);
    assert_eq!(store.sync_history(Some(&edit.id))?.len(), 2);
    drop(store);
    let reopened = LocalStore::open_existing(&path)?;
    assert!(reopened.read_record(&edit.id)?.is_none());
    assert_eq!(reopened.sync_history(Some(&edit.id))?.len(), 2);
    Ok(())
}
