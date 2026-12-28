#![cfg(test)]
use super::*;
use respire_protocol::LocalRecord;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

fn fixture(path: &std::path::Path) -> Result<LocalStore> {
    let store = LocalStore::create_preview(path)?;
    let root = path.parent().unwrap().canonicalize()?;
    store.install_store_scope(
        &crate::transport::local::StoreScope {
            installation: root.clone(),
            profile: root,
            database: path.canonicalize()?,
            owner: "routing".into(),
            generation: "one".into(),
            space: "parent".into(),
        },
        Some("synthetic"),
    )?;
    Ok(store)
}

fn original(title: &str) -> Result<LocalRecord> {
    Ok(LocalRecord {
        id: "entry".into(),
        user: "routing".into(),
        deleted: false,
        updated_at: "2026-10-01T00:00:00Z".into(),
        payload: serde_json::from_value(json!({
            "kind":"context","tags":" a, b ","title":title,"content":"full body tail",
            "user":"author","computer":"fixture","project":"p","parent_id":"parent",
            "created_at":"created","updated_at":"inner","importance":"important"
        }))?,
    })
}

fn rewrite(store: &LocalStore, keys: &SessionKeys, title: &str, cursor: u64) -> Result<()> {
    let mut record = original(title)?;
    crate::transport::local::structured_record::write(&store.connection, &record, Some(false))?;
    record.payload.tags = "a,b".into();
    record.payload.title = "old edit".into();
    let blob = crate::MemoryEngine::seal_record(keys, record)?;
    store.apply_legacy(keys, vec![blob], cursor)?;
    Ok(())
}

fn all(store: &LocalStore) -> Result<BTreeMap<String, Value>> {
    let mut after = None;
    let mut found = BTreeMap::new();
    loop {
        let (rows, next) = store.local_compatibility_history(Some("entry"), after.as_deref())?;
        for row in rows {
            assert!(found
                .insert(row["epoch"].as_str().unwrap().to_owned(), row)
                .is_none());
        }
        if next.is_none() {
            break;
        }
        after = next;
    }
    Ok(found)
}

#[test]
fn compatibility_all_201_originals_are_discoverable_and_only_explicitly_reclaimed() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("local.db");
    let store = fixture(&path)?;
    let keys = SessionKeys::from_urk([11; 32])?;
    for n in 0..201 {
        rewrite(&store, &keys, &format!("original {n}"), n + 1)?;
    }
    assert_eq!(store.sync_counts()?, (0, 201, 0));
    store.maintain_sync_storage()?;
    drop(store);
    let store = LocalStore::open_existing(&path)?;
    // Place historical analysis/inbox rows on both sides of the local namespace.
    // A lower-bound-only cursor can still walk these unrelated epochs.
    store.connection.execute_batch(
        "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM n WHERE x<10000)
         INSERT INTO sync_conflict_analysis(epoch,rev,kind,head_rev,reason)
         SELECT (CASE WHEN x%2=0 THEN 'a:unrelated:' ELSE 'z:unrelated:' END)||printf('%05d',x),
           1,'conflict',0,'incoming_compatibility_field_loss' FROM n;
         INSERT INTO sync_inbox(epoch,rev,id,status,wire)
         SELECT epoch,rev,'unrelated','applied','{}' FROM sync_conflict_analysis
         WHERE epoch GLOB 'a:unrelated:*' OR epoch GLOB 'z:unrelated:*';",
    )?;
    for id in [None, Some("entry")] {
        for after in ["", "local:compatibility:0000"] {
            let mut statement = store
                .connection
                .prepare(&format!("EXPLAIN QUERY PLAN {LOCAL_HISTORY_SQL}"))?;
            let plan = statement
                .query_map(params![after, id], |row| row.get::<_, String>(3))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            eprintln!("compatibility history plan id={id:?} after={after:?}: {plan:?}");
            assert!(
                !plan
                    .iter()
                    .any(|step| step.starts_with("SCAN a") || step.starts_with("SCAN i")),
                "{plan:?}"
            );
            assert!(
                plan.iter().any(|step| step.contains("SEARCH a")
                    && step.contains("epoch>?")
                    && step.contains("epoch<?")),
                "{plan:?}"
            );
        }
    }
    let (first, next) = store.local_compatibility_history(Some("entry"), None)?;
    assert_eq!(first.len(), 200);
    let (last, end) = store.local_compatibility_history(Some("entry"), next.as_deref())?;
    assert_eq!(last.len(), 1);
    assert!(end.is_none());
    let (global_first, global_next) = store.local_compatibility_history(None, None)?;
    assert_eq!(global_first, first);
    assert_eq!(global_next, next);
    let (global_last, global_end) =
        store.local_compatibility_history(None, global_next.as_deref())?;
    assert_eq!(global_last, last);
    assert!(global_end.is_none());
    let found = all(&store)?;
    assert_eq!(found.len(), 201);
    let mut titles = BTreeSet::new();
    for value in found.values() {
        let blob: StoredMemory = serde_json::from_value(value["blob"].clone())?;
        let payload: Value =
            serde_json::from_str(&keys.decrypt_content(&blob.ciphertext, &blob.nonce)?)?;
        titles.insert(payload["title"].as_str().unwrap().to_owned());
    }
    assert_eq!(titles.len(), 201);
    let epoch = first[0]["epoch"].as_str().unwrap();
    store.keep_local_compatibility_current(epoch, 1)?;
    store.keep_local_compatibility_current(epoch, 1)?;
    assert_eq!(store.sync_counts()?, (0, 200, 0));
    assert!(store.outgoing_resolutions()?.is_empty());
    assert!(store.outgoing()?.is_empty());
    assert_eq!(
        store.read_record("entry")?.unwrap().payload.title,
        "old edit"
    );
    store.maintain_sync_storage()?;
    drop(store);
    let store = LocalStore::open_existing(&path)?;
    store.keep_local_compatibility_current(epoch, 1)?;
    let remaining = all(&store)?;
    assert_eq!(remaining.len(), 200);
    for (epoch, value) in remaining {
        assert_eq!(value, found[&epoch]);
    }
    assert_eq!(
        store.processed_conflict_action(epoch, 1)?.as_deref(),
        Some("keep_current")
    );
    Ok(())
}

#[test]
fn compatibility_restore_settles_only_after_content_acceptance_and_never_sends_resolution(
) -> Result<()> {
    for accepted in [false, true] {
        let dir = tempfile::tempdir()?;
        let store = fixture(&dir.path().join("local.db"))?;
        let keys = SessionKeys::from_urk([11; 32])?;
        rewrite(&store, &keys, "recover me", 1)?;
        let epoch = all(&store)?.into_keys().next().unwrap();
        store.begin_sync_epoch("server")?;
        store.restore_sync_version(&keys, None, Some(1), Some(&epoch))?;
        assert!(store.keep_local_compatibility_current(&epoch, 1).is_err());
        assert_eq!(store.processed_conflict_action(&epoch, 1)?, None);
        assert!(store.outgoing_resolutions()?.is_empty());
        store.maintain_sync_storage()?;
        assert_eq!(all(&store)?.len(), 1);
        let seal = store
            .prepare_outbox_seal(&keys, store.outgoing_boundary()?)?
            .unwrap();
        store.commit_outbox_seal(seal)?;
        let outgoing = store.outgoing()?;
        assert_eq!(outgoing.len(), 1);
        store.acknowledge(
            &outgoing,
            &[Receipt {
                op_id: outgoing[0].op_id.clone(),
                status: if accepted {
                    "applied"
                } else {
                    "conflict_saved"
                }
                .into(),
                stored_rev: 2,
                head_rev: 2,
            }],
            false,
        )?;
        assert!(store.outgoing_resolutions()?.is_empty());
        if accepted {
            assert_eq!(
                store.processed_conflict_action(&epoch, 1)?.as_deref(),
                Some("restore")
            );
        } else {
            assert_eq!(store.processed_conflict_action(&epoch, 1)?, None);
            store.maintain_sync_storage()?;
            assert_eq!(all(&store)?.len(), 1);
            store.keep_local_compatibility_current(&epoch, 1)?;
        }
        store.maintain_sync_storage()?;
        assert!(all(&store)?.is_empty());
    }
    Ok(())
}

#[test]
fn compatibility_restore_completion_rolls_back_when_queue_cleanup_fails() -> Result<()> {
    for maintenance in [false, true] {
        for legacy in [false, true] {
            eprintln!("restore completion maintenance={maintenance} legacy={legacy}");
            let dir = tempfile::tempdir()?;
            let path = dir.path().join("local.db");
            let store = fixture(&path)?;
            let keys = SessionKeys::from_urk([11; 32])?;
            rewrite(&store, &keys, "recover me", 1)?;
            let epoch = all(&store)?.into_keys().next().unwrap();
            if !legacy {
                store.begin_sync_epoch("server")?;
            }
            store.restore_sync_version(&keys, None, Some(1), Some(&epoch))?;
            let seal = store
                .prepare_outbox_seal(&keys, store.outgoing_boundary()?)?
                .unwrap();
            store.commit_outbox_seal(seal)?;
            let outgoing = store.outgoing()?;
            assert_eq!(outgoing.len(), 1);
            if maintenance {
                // Maintenance reconciles an already accepted content operation.
                store.connection.execute(
                    "UPDATE sync_outbox SET state=?1 WHERE op_id=?2",
                    params![if legacy { "legacy" } else { "applied" }, outgoing[0].op_id],
                )?;
            }
            let before = all(&store)?;
            let queued_sql =
                "SELECT json_array(epoch,conflict_rev,action,expected_head_rev,restore_op_id)
                FROM sync_resolution_outbox WHERE epoch=?1 AND conflict_rev=1";
            let queued: String = store
                .connection
                .query_row(queued_sql, [&epoch], |r| r.get(0))?;
            let state_sql = "SELECT state FROM sync_outbox WHERE op_id=?1";
            let state: String =
                store
                    .connection
                    .query_row(state_sql, [&outgoing[0].op_id], |r| r.get(0))?;
            store.connection.execute_batch(
                "CREATE TEMP TRIGGER interrupt_restore_cleanup BEFORE DELETE ON sync_resolution_outbox
                 BEGIN SELECT RAISE(ABORT,'restore cleanup interrupted'); END;",
            )?;
            let complete = |store: &LocalStore| -> Result<()> {
                if maintenance {
                    store.maintain_sync_storage()
                } else if legacy {
                    store.acknowledge_legacy(&outgoing, &[true]).map(|_| ())
                } else {
                    store
                        .acknowledge(
                            &outgoing,
                            &[Receipt {
                                op_id: outgoing[0].op_id.clone(),
                                status: "applied".into(),
                                stored_rev: 2,
                                head_rev: 2,
                            }],
                            false,
                        )
                        .map(|_| ())
                }
            };
            assert!(complete(&store)
                .unwrap_err()
                .to_string()
                .contains("restore cleanup interrupted"));
            assert_eq!(store.processed_conflict_action(&epoch, 1)?, None);
            assert_eq!(all(&store)?, before);
            assert_eq!(
                store
                    .connection
                    .query_row::<String, _, _>(queued_sql, [&epoch], |r| r.get(0))?,
                queued
            );
            assert_eq!(
                store.connection.query_row::<String, _, _>(
                    state_sql,
                    [&outgoing[0].op_id],
                    |r| r.get(0)
                )?,
                state
            );
            drop(store);

            let store = LocalStore::open_existing(&path)?;
            assert_eq!(store.processed_conflict_action(&epoch, 1)?, None);
            assert_eq!(all(&store)?, before);
            assert_eq!(
                store
                    .connection
                    .query_row::<String, _, _>(queued_sql, [&epoch], |r| r.get(0))?,
                queued
            );
            complete(&store)?;
            assert_eq!(
                store.processed_conflict_action(&epoch, 1)?.as_deref(),
                Some("restore")
            );
            assert!(!store.connection.prepare(queued_sql)?.exists([&epoch])?);
            assert!(store.outgoing_resolutions()?.is_empty());
            store.maintain_sync_storage()?;
            assert!(all(&store)?.is_empty());
        }
    }
    Ok(())
}
