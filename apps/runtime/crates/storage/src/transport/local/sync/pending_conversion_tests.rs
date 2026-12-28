#![cfg(test)]

use super::super::{LocalStore, Receipt};
use super::*;
use rusqlite::{params, Connection, TransactionBehavior};
use serde_json::{json, Value};
use std::path::Path;

const V1: Binding = Binding::Bound { epoch: None };
const V2: Binding = Binding::Bound {
    epoch: Some("epoch"),
};

fn fixture(path: &Path, keys: &SessionKeys) -> Result<LocalStore> {
    let store = LocalStore::open(path)?;
    let db = &store.connection;
    db.execute("INSERT INTO sync_base VALUES('x',17)", [])?;
    for title in ["A", "B"] {
        let raw = json!({"title":title,"kind":"context","content":"\u{96ea}".repeat(501)+title,
            "tags":"","user":"inner","computer":"","project":"","emotion":-1.0,
            "updated_at":"2025-12-31T00:00:00Z","created_at":"2025-01-01T00:00:00Z","future":{"null":null}});
        let (nonce, cipher) = keys.encrypt_content(&raw.to_string())?;
        db.execute(
            "INSERT INTO memories(id,user,updated_at,ciphertext,nonce,dirty)
            VALUES('x','route','2026-01-01T00:00:00Z',?1,?2,1) ON CONFLICT(id) DO UPDATE SET
            ciphertext=excluded.ciphertext,nonce=excluded.nonce",
            params![cipher, nonce],
        )?;
    }
    db.execute_batch("INSERT INTO sync_recovery_intents SELECT 'epoch',5,17,op_id FROM sync_outbox WHERE seq=2;
        INSERT INTO sync_resolution_outbox SELECT 'epoch',5,'take_incoming',17,op_id FROM sync_outbox WHERE seq=2;")?;
    Ok(store)
}

fn migrate(
    db: &Connection,
    keys: &SessionKeys,
    binding: Option<Binding<'_>>,
    missing: &[&str],
) -> Result<(Inventory, usize)> {
    let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
    // Stand in for the additive content column owned by #391.
    tx.execute_batch("ALTER TABLE memories ADD COLUMN content TEXT")?;
    let backfilled = backfill(&tx, missing)?;
    let inventory = convert(&tx, keys, binding, |_, _| Ok(()))?;
    tx.commit()?;
    Ok((inventory, backfilled))
}

#[test]
fn lost_reply_and_unsent_child_retry_original_operations() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("bound.db");
    let keys = SessionKeys::from_urk([7; 32])?;
    let store = fixture(&path, &keys)?;
    store.begin_sync_epoch("epoch")?;
    let sent = store.outgoing()?;
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].base_rev, Some(17));
    assert_eq!(sent[1].parent_op_id.as_ref(), Some(&sent[0].op_id));
    let (inventory, backfilled) = migrate(&store.connection, &keys, Some(V2), &[])?;
    assert_eq!(inventory.recovery, Recovery::RetryV2);
    assert_eq!((inventory.versions, backfilled), (2, 0));
    drop(store);
    let store = LocalStore::reopen_partial_fixture(&path)?;
    store.begin_sync_epoch("epoch")?;
    let retry = store.outgoing()?;
    assert_eq!(serde_json::to_vec(&retry)?, serde_json::to_vec(&sent)?);
    let mut effects = std::collections::HashSet::from([sent[0].op_id.clone()]);
    assert!(!effects.insert(retry[0].op_id.clone()));
    assert!(effects.insert(retry[1].op_id.clone()));
    let receipts: Vec<_> = retry
        .iter()
        .enumerate()
        .map(|(i, op)| Receipt {
            op_id: op.op_id.clone(),
            status: "applied".into(),
            stored_rev: 18 + i as i64,
            head_rev: 19,
        })
        .collect();
    store.acknowledge(&retry, &receipts, false)?;
    assert!(store.outgoing()?.is_empty());
    assert!(store.connection.prepare("SELECT 1 FROM sync_recovery_intents i JOIN sync_resolution_outbox r ON i.op_id=r.restore_op_id WHERE i.op_id=?1")?.exists([&sent[1].op_id])?);
    Ok(())
}

#[test]
fn legacy_refetch_before_retry_and_proven_backfill_once() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("legacy.db");
    let keys = SessionKeys::from_urk([8; 32])?;
    let store = fixture(&path, &keys)?;
    let db = &store.connection;
    db.execute_batch(
        "INSERT INTO memories(id,user,updated_at,dirty,deleted) VALUES('old','route','2026-01-01T00:00:00Z',0,1);
        UPDATE memories SET dirty=1 WHERE id='old';",
    )?;
    assert!(migrate(db, &keys, Some(V1), &[]).is_err());
    let (inventory, backfilled) = migrate(db, &keys, Some(V1), &["old"])?;
    assert_eq!(inventory.recovery, Recovery::RefetchV1);
    assert_eq!(backfilled, 1);
    let before = store.outgoing()?;
    assert_eq!(before.len(), 3);
    assert!(before[2].blob.deleted && before[2].blob.ciphertext.is_empty());
    assert_eq!(
        (before[2].parent_op_id.clone(), before[2].base_rev),
        (None, None)
    );
    store.apply_legacy(&keys, vec![before[0].blob.clone()], 23)?;
    assert_eq!(store.meta_get("sync_cursor")?.as_deref(), Some("23"));
    drop(store);
    for _ in 0..2 {
        let reopened = LocalStore::reopen_partial_fixture(&path)?;
        reopened
            .connection
            .execute_batch(include_str!("../sync_schema.sql"))?;
        assert_eq!(
            serde_json::to_vec(&reopened.outgoing()?)?,
            serde_json::to_vec(&before[1..])?
        );
        // The exact V1 echo confirms only the first operation. Its child keeps its identity.
        assert!(reopened.connection.prepare("SELECT 1 FROM sync_outbox WHERE op_id=?1 AND state='legacy'")?
            .exists([&before[0].op_id])?);
    }
    Ok(())
}

#[test]
fn children_retain_distinct_history_without_uploads() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut all = std::collections::HashSet::new();
    for (name, key) in [("parent", 1), ("alpha", 2), ("beta", 3)] {
        let path = dir.path().join(name);
        let keys = SessionKeys::from_urk([key; 32])?;
        let store = fixture(&path, &keys)?;
        let original = store.outgoing()?;
        let (inventory, backfilled) = migrate(&store.connection, &keys, Some(Binding::Device), &[])?;
        assert_eq!(inventory.recovery, Recovery::LocalHistory);
        assert_eq!(backfilled, 0);
        drop(store);
        let store = LocalStore::reopen_partial_fixture(&path)?;
        store
            .connection
            .execute_batch(include_str!("../sync_schema.sql"))?;
        assert_eq!(store.outgoing_boundary()?, 0);
        assert!(store.outgoing_resolutions()?.is_empty());
        assert!(store.outgoing()?.is_empty());
        for op in original {
            assert!(all.insert(op.op_id.clone()));
            assert!(store.connection.prepare("SELECT 1 FROM sync_outbox WHERE state='device_pending' AND op_id=?1 AND ciphertext=?2 AND nonce=?3")?.exists(params![op.op_id,op.blob.ciphertext,op.blob.nonce])?);
        }
    }
    assert_eq!(all.len(), 6);
    Ok(())
}

#[test]
fn refuse_ambiguous_or_damaged_evidence_atomically() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let keys = SessionKeys::from_urk([9; 32])?;
    let store = fixture(&dir.path().join("bad.db"), &keys)?;
    let db = &store.connection;
    assert!(migrate(db, &keys, None, &[]).is_err());
    assert!(migrate(db, &keys, Some(V2), &[]).is_err());
    assert!(migrate(db, &keys, Some(V1), &["x"]).is_err());
    for mutation in [
        "UPDATE sync_outbox SET state='unknown' WHERE seq=1",
        "UPDATE sync_outbox SET nonce='' WHERE seq=1",
        "UPDATE sync_outbox SET op_id='' WHERE seq=1",
        "UPDATE sync_outbox SET parent_op_id='missing' WHERE seq=2",
        "UPDATE sync_outbox SET user='wrong' WHERE seq=2",
        "UPDATE sync_resolution_outbox SET restore_op_id='lost'",
        "DELETE FROM sync_outbox WHERE seq=1",
    ] {
        let tx = store.connection.unchecked_transaction()?;
        tx.execute(mutation, [])?;
        assert!(
            convert(&tx, &keys, Some(V1), |_, _| Ok(())).is_err(),
            "{mutation}"
        );
        tx.rollback()?;
    }
    let tx = db.unchecked_transaction()?;
    tx.execute_batch("ALTER TABLE memories ADD COLUMN content TEXT")?;
    convert(&tx, &keys, Some(V1), |_, _| Ok(()))?;
    tx.rollback()?;
    assert!(!db
        .prepare("SELECT 1 FROM pragma_table_info('sync_outbox') WHERE name='local_payload'")?
        .exists([])?);
    assert_eq!(store.outgoing()?.len(), 2);
    Ok(())
}

#[test]
#[ignore = "requires frozen #364 replay.generate output under CARGO_TARGET_DIR/oracle"]
fn frozen_pending() -> Result<()> {
    let root = std::path::PathBuf::from(std::env::var("CARGO_TARGET_DIR")?)
        .join("oracle");
    let source = Connection::open_with_flags(
        root.join("source.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    let mut db = Connection::open_in_memory()?;
    rusqlite::backup::Backup::new(&source, &mut db)?.step(-1)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch("ALTER TABLE memories ADD COLUMN content TEXT")?;
    let mut snapshots = Vec::new();
    let report = convert(
        &tx,
        &SessionKeys::from_urk([42; 32])?,
        Some(V1),
        |op, raw| {
            snapshots.push(json!([op, serde_json::from_str::<Value>(raw.unwrap())?]));
            Ok(())
        },
    )?;
    assert_eq!(report.versions, 2);
    tx.commit()?;
    db.backup(rusqlite::DatabaseName::Main, root.join("pending.db"), None)?;
    std::fs::write(root.join("pending.json"), serde_json::to_vec(&snapshots)?)?;
    Ok(())
}

#[test]
fn v0_mixed_envelopes_and_uncaptured_head_preserve_older_pending() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("legacy.db");
    std::fs::write(
        &path,
        include_bytes!("../../../../../../../../test-cases/fixtures/db/respire-1x-synthetic.db"),
    )?;
    let db = Connection::open(path)?;
    super::super::super::witness::register_witness_functions(&db)?;
    let keys = SessionKeys::from_urk([5; 32])?;
    let legacy = SessionKeys::from_legacy_urk([5; 32])?;
    for (writer, title) in [(&legacy, "before"), (&keys, "after")] {
        let raw = json!({"title":title,"content":title,"kind":"context","tags":"",
            "user":"author","computer":"","project":"","emotion":0.0,
            "created_at":"created","updated_at":"inner"});
        let (nonce, cipher) = writer.encrypt_content(&raw.to_string())?;
        db.execute(
            "INSERT INTO memories(id,user,updated_at,ciphertext,nonce,dirty)
            VALUES('x','route','clock',?1,?2,1) ON CONFLICT(id) DO UPDATE SET
            dirty=0,ciphertext=excluded.ciphertext,nonce=excluded.nonce",
            params![cipher, nonce],
        )?;
    }
    db.execute("UPDATE memories SET dirty=1 WHERE id='x'", [])?;
    let tx = Transaction::new_unchecked(&db, TransactionBehavior::Immediate)?;
    tx.execute_batch("ALTER TABLE memories ADD COLUMN content TEXT")?;
    let mut versions = Vec::new();
    let backfilled = backfill(&tx, &["x"])?;
    let report = convert(&tx, &keys, Some(V1), |_, raw| {
        versions.push(serde_json::from_str::<PayloadV2>(raw.unwrap())?.title);
        Ok(())
    })?;
    assert_eq!(versions, ["before", "after"]);
    assert_eq!(backfilled, 1);
    assert_eq!(report.versions, 2);
    tx.commit()?;
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM sync_outbox WHERE base_rev IS NULL AND parent_op_id IS NULL",
            [],
            |r| r.get::<_, usize>(0)
        )?,
        2
    );
    Ok(())
}
