#![cfg(test)]

use super::super::sync::pending_conversion::{convert, Binding};
use super::*;
use crate::SessionKeys;
use respire_protocol::LocalRecord;
use serde_json::json;
use std::path::Path;

fn migrated(root: &Path, space: &str) -> Result<(LocalStore, StoreScope)> {
    let path = root.join(format!("{space}.db"));
    let store = LocalStore::open(&path)?;
    let scope = StoreScope {
        installation: root.canonicalize()?,
        profile: root.canonicalize()?,
        database: path.canonicalize()?,
        generation: uuid::Uuid::new_v4().to_string(),
        space: space.into(),
        owner: "alice".into(),
    };
    let keys = SessionKeys::from_urk(respire_crypto::crypto::generate_key())?;
    let db = &store.connection;
    let mut record = LocalRecord {
        id: "shared".into(),
        user: "route".into(),
        deleted: false,
        updated_at: "2026-01-01T00:00:00Z".into(),
        payload: serde_json::from_value(json!({"title":space,"kind":"context","content":"first",
            "tags":"","user":"author","computer":"","project":"","emotion":-1.0,
            "updated_at":"inner","created_at":"created"}))?,
    };
    for content in ["first", "latest"] {
        record.payload.content = content.into();
        let (nonce, cipher) = keys.encrypt_content(&serde_json::to_string(&record.payload)?)?;
        db.execute(
            "INSERT INTO memories(id,user,updated_at,ciphertext,nonce,dirty)
            VALUES('shared','route',?1,?2,?3,1) ON CONFLICT(id) DO UPDATE SET
            ciphertext=excluded.ciphertext,nonce=excluded.nonce",
            params![record.updated_at, cipher, nonce],
        )?;
    }
    store.install_structured_source()?;
    let tx = db.unchecked_transaction()?;
    structured_record::write(&tx, &record, None)?;
    let inventory = convert(&tx, &keys, Some(Binding::Device), &[], |_, _| Ok(()))?;
    assert_eq!(inventory.versions, 2);
    store.install_store_scope(&scope, None)?;
    tx.commit()?;
    Ok((store, scope))
}

fn operations(store: &LocalStore) -> Result<Vec<(String, String, Option<String>)>> {
    let mut q = store
        .connection
        .prepare("SELECT state,op_id,parent_op_id FROM sync_outbox ORDER BY seq")?;
    let rows = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

#[test]
fn handoff_refuses_partial_capture_without_schema_or_receipt_changes() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (_original, scope) = migrated(root.path(), "alpha")?;
    let path = root.path().join("partial.db");
    let partial = LocalStore::open(&path)?;
    partial.install_structured_source()?;
    let scope = StoreScope { database: path.canonicalize()?, ..scope };
    let schema = || -> Result<String> {
        Ok(partial.connection.query_row(
            "SELECT group_concat(sql, char(10)) FROM (SELECT sql FROM sqlite_schema ORDER BY type,name)",
            [], |row| row.get(0),
        )?)
    };
    let before = schema()?;
    assert!(partial.install_store_scope(&scope, None).is_err());
    assert_eq!(schema()?, before);
    assert!(!partial.has_capture()?);
    assert!(partial.receipt()?.is_none());
    Ok(())
}

#[test]
fn first_bind_fences_concurrent_edits_and_preserves_device_history() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (parent, parent_scope) = migrated(root.path(), "parent")?;
    let (beta, beta_scope) = migrated(root.path(), "beta")?;
    let (alpha, scope) = migrated(root.path(), "alpha")?;
    let history = operations(&alpha)?;
    let siblings = (operations(&parent)?, operations(&beta)?);
    assert_eq!(history.len(), 2);
    assert!(history.iter().all(|row| row.0 == "device_pending"));
    assert_eq!(alpha.verified_store_owner(&scope)?, "alice");
    for other in [&parent_scope, &beta_scope] {
        assert!(alpha.verified_store_owner(other).is_err());
    }
    let mut stale = scope.clone();
    stale.generation = "prior".into();
    assert!(alpha
        .bind_after_pull(&stale, "alice", "server", &HashSet::new())
        .is_err());
    let writer = LocalStore::reopen_partial_fixture(&scope.database)?;
    let mut edit = writer.read_record("shared")?.unwrap();
    edit.payload.content = "during pull".into();
    writer.put_record_checked(&edit, &writer.memory_revision()?)?;
    assert_eq!(operations(&alpha)?, history);
    assert!(alpha
        .bind_after_pull(&scope, "alice", "server", &HashSet::from(["shared".into()]))
        .is_err());
    assert!(!alpha.bound_to(&scope, "alice", "server")?);
    assert_eq!(alpha.bind_after_pull(&scope, "alice", "server", &HashSet::new())?, 1);
    let before = operations(&alpha)?;
    assert_eq!(&before[..2], history);
    assert_eq!(before[2].0, "unsealed");
    assert!(before[2].2.is_none());
    let payload: Vec<u8> = alpha.connection.query_row(
        "SELECT local_payload FROM sync_outbox WHERE state='unsealed'",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&payload)?["content"],
        "during pull"
    );
    drop(alpha);
    let alpha = LocalStore::reopen_partial_fixture(&scope.database)?;
    assert_eq!(alpha.bind_after_pull(&scope, "alice", "server", &HashSet::new())?, 0);
    assert!(alpha
        .bind_after_pull(&scope, "alice", "other", &HashSet::new())
        .is_err());
    assert_eq!(operations(&alpha)?, before);
    edit.payload.content = "offline".into();
    writer.put_record_checked(&edit, &writer.memory_revision()?)?;
    assert!(writer.forget_memory_exact("shared")?);
    let after = operations(&alpha)?;
    assert_eq!(after.len(), 5);
    assert_eq!(after[3].2.as_ref(), Some(&before[2].1));
    assert_eq!(after[4].2.as_ref(), Some(&after[3].1));
    assert_eq!(siblings, (operations(&parent)?, operations(&beta)?));
    for store in [&parent, &beta, &alpha] {
        assert!(store.outgoing()?.is_empty());
    }
    Ok(())
}

#[test]
fn partial_capture_rolls_back_and_missing_or_malformed_receipts_fail_closed() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (store, scope) = migrated(root.path(), "alpha")?;
    let mut edit = store.read_record("shared")?.unwrap();
    edit.id = "z".into();
    store.put_record(&edit)?;
    let history = operations(&store)?;
    store.connection.execute_batch("CREATE TEMP TRIGGER interrupt BEFORE INSERT ON sync_outbox WHEN NEW.id='z' BEGIN SELECT RAISE(ABORT,'stop'); END;")?;
    assert!(store
        .bind_after_pull(&scope, "alice", "server", &HashSet::new())
        .is_err());
    assert_eq!(operations(&store)?, history);
    assert!(!store.bound_to(&scope, "alice", "server")?);
    store.connection.execute_batch("DROP TRIGGER interrupt")?;
    assert_eq!(store.bind_after_pull(&scope, "alice", "server", &HashSet::new())?, 2);
    store.meta_set(KEY, "invalid")?;
    assert!(store.verified_store_owner(&scope).is_err());
    assert!(store.put_record(&edit).is_err());
    store
        .connection
        .execute("DELETE FROM meta WHERE key=?1", [KEY])?;
    assert!(store.put_record(&edit).is_err());
    assert!(store.bound_to(&scope, "alice", "server").is_err());
    Ok(())
}

#[test]
fn competing_binders_publish_once_and_prepared_edit_joins_the_new_queue() -> Result<()> {
    use std::sync::Barrier;
    let dir = tempfile::tempdir()?;
    let (writer, scope) = migrated(dir.path(), "alpha")?;
    let first = LocalStore::reopen_partial_fixture(&scope.database)?;
    let second = LocalStore::reopen_partial_fixture(&scope.database)?;
    let revision = writer.memory_revision()?;
    let mut edit = writer.read_record("shared")?.unwrap();
    edit.payload.content = "prepared before binding".into();
    let start = Barrier::new(2);
    let bind = |store: LocalStore| {
        start.wait();
        store.bind_after_pull(&scope, "alice", "server", &HashSet::new())
    };
    let mut counts = std::thread::scope(|threads| -> Result<[usize; 2]> {
        let other = threads.spawn(|| bind(first));
        Ok([bind(second)?, other.join().unwrap()?])
    })?;
    counts.sort();
    assert_eq!(counts, [0, 1]);
    writer.put_record_checked(&edit, &revision)?;
    let queue = operations(&writer)?;
    assert_eq!(queue.len(), 4);
    assert_eq!(queue[3].2.as_ref(), Some(&queue[2].1));
    assert_eq!(writer.verified_store_owner(&scope)?, scope.owner);
    Ok(())
}
