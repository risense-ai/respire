#![cfg(test)]

//! Capture fixtures exercise explicit writes, not binding admission or sealing.
use super::*;
use super::super::{read, tests::store};
use rusqlite::Connection;
use anyhow::Context;
use serde_json::{json, Value};


// Use #427's real source triggers so tail-only edits invalidate revision and
// witness state in the same transaction as the immutable snapshot.
pub(super) fn fixture(db: Connection) -> Result<LocalStore> {
    let store = store(db)?;
    store.connection.execute_batch(include_str!("../resident_schema.sql"))?;
    store.install_structured_source()?;
    store.install_structured_capture()?;
    install_bound_scope(&store)?;
    Ok(store)
}

pub(super) fn install_bound_scope(store: &LocalStore) -> Result<()> {
    let database = store.database_path().context("file-backed scope fixture required")?.canonicalize()?;
    let root = database.parent().context("fixture parent required")?.to_path_buf();
    let scope = crate::transport::local::store_scope::StoreScope {
        installation: root.clone(), profile: root, database,
        generation: "capture-fixture".into(), space: "capture".into(), owner: "routing".into(),
    };
    store.install_store_scope(&scope, Some("https://fixture.invalid"))
}

fn record() -> Result<LocalRecord> {
    Ok(LocalRecord {
        id: "entry".into(), user: "routing".into(), updated_at: "outer".into(),
        deleted: false,
        payload: serde_json::from_value(json!({
            "title":"first", "content":"🌲".repeat(512) + "A", "kind":"future",
            "user":"author", "updated_at":"inner", "created_at":"created",
            "tags":"a,b", "computer":"host", "project":"project", "emotion":0.25,
            "see_also":["b","a","b"], "future":{"nested":[null,2]}
        }))?,
    })
}

fn snapshots(store: &LocalStore) -> Result<Vec<Value>> {
    let mut query = store.connection.prepare(
        "SELECT seq,op_id,parent_op_id,base_rev,deleted,local_payload,
            id='entry' AND user='routing' AND updated_at='outer' AND state='unsealed'
            AND ciphertext='' AND nonce='' AND embedding_enc=''
         FROM sync_outbox ORDER BY seq",
    )?;
    let mut rows = query.query([])?;
    let mut versions = Vec::new();
    while let Some(row) = rows.next()? {
        assert!(row.get::<_, bool>(6)?);
        versions.push(json!([
            row.get::<_, i64>(0)?, row.get::<_, String>(1)?,
            row.get::<_, Option<String>>(2)?, row.get::<_, Option<i64>>(3)?,
            row.get::<_, bool>(4)?,
            serde_json::from_slice::<Value>(row.get_ref(5)?.as_blob()?)?
        ]));
    }
    Ok(versions)
}

#[test]
fn offline_snapshots_keep_parent_base_body_and_rollback_across_reopen() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("capture.db");
    let store = fixture(Connection::open(&path)?)?;
    let mut edit = record()?;
    let first = serde_json::to_value(&edit.payload)?;
    store.put_record(&edit)?;
    let first_revision = store.memory_revision()?;
    store.connection.execute("INSERT INTO sync_base VALUES('entry',41)", [])?;
    edit.payload.content.pop();
    edit.payload.content.push('B');
    let second = serde_json::to_value(&edit.payload)?;
    store.put_record(&edit)?;
    assert_ne!(store.memory_revision()?, first_revision);
    store.connection.execute("UPDATE sync_base SET rev=42", [])?;
    edit.deleted = true;
    store.put_record(&edit)?;
    store.connection.execute("UPDATE memories SET recall_count=1", [])?;
    let versions = snapshots(&store)?;
    assert_eq!(versions.len(), 3);
    let ids: Vec<_> = versions.iter().map(|row| row[1].clone()).collect();
    assert!(ids.iter().all(|id| id.as_str().unwrap().len() == 32));
    assert_eq!(versions, vec![
        json!([1,ids[0],null,null,false,first]),
        json!([2,ids[1],ids[0],41,false,second]),
        json!([3,ids[2],ids[1],42,true,second]),
    ]);
    let revision = store.memory_revision()?;
    let witness = store.witness_verify()?;
    assert!(witness.intact);
    store.connection.execute_batch(
        "CREATE TEMP TRIGGER abort_capture AFTER INSERT ON sync_outbox BEGIN
            SELECT RAISE(ABORT,'injected capture failure'); END;",
    )?;
    edit.deleted = false;
    edit.payload.content = "retry".into();
    assert!(store.put_record(&edit).unwrap_err().to_string().contains("injected capture failure"));
    assert_eq!(store.memory_revision()?, revision);
    assert_eq!(store.witness_verify()?.count, witness.count);
    assert_eq!(store.witness_verify()?.head, witness.head);
    assert!(store.witness_verify()?.intact);
    assert_eq!(snapshots(&store)?, versions);
    assert_eq!(serde_json::to_value(read(&store.connection, "entry")?.unwrap().payload)?, second);
    store.maintain_sync_storage()?;
    drop(store);

    // Reopen the initialized fixture without introducing candidate lifecycle APIs.
    let store = LocalStore::open_existing(&path)?;
    assert_eq!(snapshots(&store)?, versions);
    let head = read(&store.connection, "entry")?.unwrap();
    assert!(head.deleted);
    assert_eq!(serde_json::to_value(head.payload)?, second);
    store.put_record(&edit)?;
    let retry = snapshots(&store)?;
    assert_eq!(retry.len(), 4);
    assert_eq!(retry[3][2], ids[2]);
    assert_eq!(retry[3][5]["content"], "retry");
    Ok(())
}

#[test]
fn capture_guards_reject_legacy_writes_mutation_and_discard() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = fixture(Connection::open(dir.path().join("capture.db"))?)?;
    let edit = record()?;
    store.put_record(&edit)?;
    let original = snapshots(&store)?;
    for sql in [
        "UPDATE sync_outbox SET op_id='replacement'",
        "UPDATE sync_outbox SET parent_op_id='replacement'",
        "UPDATE sync_outbox SET base_rev=999",
        "UPDATE sync_outbox SET local_payload=x'00'",
        "UPDATE sync_outbox SET ciphertext='sealed',nonce='iv'",
        "UPDATE sync_outbox SET state='pending'",
        "UPDATE sync_outbox SET state='applied'",
        "DELETE FROM sync_outbox",
        "INSERT INTO memories(id,dirty,ciphertext,nonce) VALUES('legacy',1,'sealed','iv')",
        "UPDATE memories SET ciphertext='changed',nonce='changed' WHERE id='entry'",
    ] {
        assert!(store.connection.execute_batch(sql).is_err(), "accepted {sql}");
        assert_eq!(snapshots(&store)?, original);
    }
    assert!(read(&store.connection, "legacy")?.is_none());
    let old: (String, String) = store.connection.query_row(
        "SELECT ciphertext,nonce FROM memories WHERE id='entry'", [],
        |row| Ok((row.get(0)?,row.get(1)?)),
    )?;
    assert_eq!(old, (String::new(),String::new()));
    // Installing twice must fail atomically, retaining the installed guards.
    assert!(store.install_structured_capture().is_err());
    assert!(store.connection.execute("DELETE FROM sync_outbox", []).is_err());
    assert_eq!(snapshots(&store)?, original);
    Ok(())
}

#[test]
fn missing_structured_columns_block_capture_installation_before_ddl() -> Result<()> {
    let db = Connection::open_in_memory()?;
    super::super::super::schema::migrate(&db)?;
    db.execute_batch(include_str!("../sync_schema.sql"))?;
    let store = LocalStore { connection: db };
    assert!(store.install_structured_capture().is_err());
    assert!(!store.connection.prepare(
        "SELECT 1 FROM pragma_table_info('sync_outbox') WHERE name='local_payload'",
    )?.exists([])?);
    store.connection.execute(
        "INSERT INTO memories(id,ciphertext,nonce) VALUES('legacy','sealed','iv')", [],
    )?;
    assert_eq!(store.outgoing()?.len(), 1);
    Ok(())
}

#[test]
fn legacy_backfill_skips_structured_heads_and_maintenance_retains_unsealed_parent() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(Connection::open(dir.path().join("legacy.db"))?)?;
    store.connection.execute(
        "INSERT INTO memories(id,user,updated_at,ciphertext,nonce) VALUES('entry','routing','outer','old','iv')", [],
    )?;
    let original = store.outgoing()?.remove(0);
    let edit = record()?;
    store.write_transaction(|| super::super::write(&store.connection, &edit, None))?;
    store.install_structured_capture()?;
    install_bound_scope(&store)?;
    store.put_record(&edit)?;
    store.connection.execute("UPDATE sync_outbox SET state='applied' WHERE op_id=?1", [&original.op_id])?;
    store.connection.execute_batch(
        "INSERT INTO sync_outbox(op_id,id,user,ciphertext,nonce,updated_at,deleted,state)
         VALUES('reclaim','other','routing','sealed','iv','outer',0,'applied');",
    )?;
    // Replaying legacy initialization must preserve the two actual operations.
    store.connection.execute_batch(include_str!("../sync_schema.sql"))?;
    assert_eq!(store.connection.query_row("SELECT count(*) FROM sync_outbox", [], |r| r.get::<_,i64>(0))?, 3);
    store.maintain_sync_storage()?;
    assert_eq!(store.connection.query_row("SELECT count(*) FROM sync_outbox", [], |r| r.get::<_,i64>(0))?, 2);
    assert!(store.connection.prepare("SELECT 1 FROM sync_outbox WHERE op_id=?1 AND state='applied'")?.exists([&original.op_id])?);
    assert_eq!(store.connection.query_row("SELECT parent_op_id FROM sync_outbox WHERE state='unsealed'", [], |r| r.get::<_,String>(0))?, original.op_id);
    let tuple: (String,String) = store.connection.query_row("SELECT ciphertext,nonce FROM memories WHERE id='entry'", [], |r| Ok((r.get(0)?,r.get(1)?)))?;
    assert_eq!(tuple, ("old".into(),"iv".into()));
    Ok(())
}

#[test]
fn legacy_ciphertext_only_schema_still_captures_backfills_and_prunes() -> Result<()> {
    let db = Connection::open_in_memory()?;
    super::super::super::schema::migrate(&db)?;
    db.execute_batch(include_str!("../sync_schema.sql"))?;
    let store = LocalStore { connection: db };
    store.connection.execute("INSERT INTO memories(id,ciphertext,nonce) VALUES('legacy','sealed','iv')", [])?;
    store.connection.execute("DELETE FROM sync_outbox", [])?;
    store.connection.execute_batch(include_str!("../sync_schema.sql"))?;
    let outgoing = store.outgoing()?;
    assert_eq!(outgoing.len(), 1);
    assert_eq!(outgoing[0].blob.ciphertext, "sealed");
    store.connection.execute("UPDATE sync_outbox SET state='applied'", [])?;
    store.maintain_sync_storage()?;
    assert!(store.outgoing()?.is_empty());
    assert_eq!(store.connection.query_row("SELECT count(*) FROM sync_outbox", [], |r| r.get::<_,i64>(0))?, 0);
    Ok(())
}
