#![cfg(test)]

use super::*;
use crate::transport::protocol::Operation;
use respire_protocol::LocalRecord;
use rusqlite::params;
use std::path::Path;

fn fixture(path: &Path) -> Result<LocalStore> {
    let store = LocalStore::create_preview(path)?;
    Ok(store)
}

fn capture(store: &LocalStore, id: &str, version: usize, size: usize) -> Result<()> {
    let entry = serde_json::from_value(queue_input(id, version, size))?;
    store.put_bound_record(&LocalRecord::from_entry(&entry, "fixture"))
}

fn seal(store: &LocalStore, keys: &SessionKeys) -> Result<()> {
    let boundary = store.outgoing_boundary()?;
    while let Some(candidate) = store.prepare_outbox_seal(keys, boundary)? {
        store.commit_outbox_seal(candidate)?;
    }
    Ok(())
}

fn applied(store: &LocalStore, items: &[Operation], legacy: bool, offset: usize) -> Result<usize> {
    let receipts: Vec<_> = items
        .iter()
        .enumerate()
        .map(|(index, op)| {
            let rev = (offset + index + 1) as i64;
            Receipt {
                op_id: op.op_id.clone(),
                status: "applied".into(),
                stored_rev: rev,
                head_rev: rev,
            }
        })
        .collect();
    store.acknowledge(items, &receipts, legacy)
}

fn verify_rebuild(store: &LocalStore, old: &[Operation], boundary: i64) -> Result<Vec<Operation>> {
    assert!(store.outgoing_through(boundary)?.is_empty());
    let new = store.outgoing()?;
    assert_eq!(new.len(), old.len());
    let mut parents = std::collections::HashMap::new();
    let mut previous_seq = 0;
    for (original, replacement) in old.iter().zip(&new) {
        let seq: i64 = store.connection.query_row(
            "SELECT seq FROM sync_outbox WHERE op_id=?1 AND id=?2 AND parent_op_id IS ?3
             AND base_rev IS ?4 AND state LIKE 'rebased:%' AND ciphertext=?5 AND nonce=?6",
            params![
                original.op_id,
                original.blob.id,
                original.parent_op_id,
                original.base_rev,
                original.blob.ciphertext,
                original.blob.nonce
            ],
            |row| row.get(0),
        )?;
        assert!(previous_seq < seq && seq <= boundary);
        previous_seq = seq;
        assert!(!old.iter().any(|item| item.op_id == replacement.op_id));
        assert_eq!(
            serde_json::to_vec(&original.blob)?,
            serde_json::to_vec(&replacement.blob)?
        );
        assert_eq!(replacement.base_rev, None);
        assert_eq!(
            replacement.parent_op_id,
            parents.insert(replacement.blob.id.clone(), replacement.op_id.clone())
        );
    }
    Ok(new)
}

#[test]
fn recovery378_legacy_parent_and_explicit_reset() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("lineage.db");
    let keys = SessionKeys::from_urk([9; 32])?;
    let store = fixture(&path)?;
    store
        .connection
        .execute_batch("INSERT INTO sync_base VALUES ('a',41),('b',42)")?;
    capture(&store, "a", 1, 128)?;
    seal(&store, &keys)?;
    let parent = store.outgoing()?;
    for (index, id) in ["b", "a", "b", "a"].iter().enumerate() {
        capture(&store, id, index + 2, 128)?;
    }
    assert_eq!(applied(&store, &parent, true, 0)?, 1);
    store.maintain_sync_storage()?;
    seal(&store, &keys)?;
    let original = store.outgoing()?;
    assert_eq!(original.len(), 4);
    assert_eq!(original[1].parent_op_id.as_ref(), Some(&parent[0].op_id));
    assert_eq!(original[1].base_rev, Some(41));
    let boundary = store.outgoing_boundary()?;
    store.connection.execute_batch(
        "CREATE TEMP TRIGGER interrupt AFTER INSERT ON sync_outbox
        WHEN NEW.id='a' BEGIN SELECT RAISE(ABORT,'interrupted rebuild'); END;",
    )?;
    assert!(store
        .begin_sync_epoch("v2")
        .unwrap_err()
        .to_string()
        .contains("interrupted rebuild"));
    assert_eq!(store.meta_get("sync_v2_epoch")?, None);
    assert_eq!(
        serde_json::to_vec(&store.outgoing()?)?,
        serde_json::to_vec(&original)?
    );
    store.connection.execute_batch("DROP TRIGGER interrupt")?;
    assert!(store.begin_sync_epoch_requeued("v2")?);
    let first = verify_rebuild(&store, &original, boundary)?;
    let stale = applied(&store, &original, true, 1).unwrap_err();
    assert!(stale.to_string().contains("V1 response after V2 negotiation"));
    drop(store);
    let store = LocalStore::open_existing(&path)?;
    assert!(!store.begin_sync_epoch_requeued("v2")?);
    assert!(store.begin_sync_epoch("new").is_err());
    assert_eq!(
        serde_json::to_vec(&store.outgoing()?)?,
        serde_json::to_vec(&first)?
    );
    let boundary = store.outgoing_boundary()?;
    store.reset_sync_snapshot(&keys)?;
    let second = verify_rebuild(&store, &first, boundary)?;
    drop(store);
    let store = LocalStore::open_existing(&path)?;
    assert!(!store.begin_sync_epoch_requeued("new")?);
    assert_eq!(applied(&store, &first, false, 0)?, 0);
    assert_eq!(
        serde_json::to_vec(&store.outgoing()?)?,
        serde_json::to_vec(&second)?
    );
    assert_eq!(
        store
            .connection
            .query_row("SELECT count(*) FROM memories WHERE dirty=1", [], |r| r
                .get::<_, i64>(0))?,
        2
    );
    // A new edit during replay belongs to the next finite upload.
    let cutoff = store.outgoing_boundary()?;
    capture(&store, "a", 6, 128)?;
    seal(&store, &keys)?;
    assert_eq!(
        serde_json::to_vec(&store.outgoing_through(cutoff)?)?,
        serde_json::to_vec(&second)?
    );
    assert_eq!(applied(&store, &second, false, 0)?, 4);
    assert_eq!(applied(&store, &second, false, 0)?, 0);
    assert!(store.outgoing_through(cutoff)?.is_empty());
    store.maintain_sync_storage()?;
    let tail = store.outgoing()?;
    assert_eq!(tail.len(), 1);
    assert_eq!(tail[0].parent_op_id.as_ref(), Some(&second[3].op_id));
    assert_eq!(applied(&store, &tail, false, 4)?, 1);
    assert_eq!(store.sync_counts()?.0, 0);
    assert_eq!(
        store
            .connection
            .query_row("SELECT count(*) FROM memories WHERE dirty=1", [], |row| row
                .get::<_, i64>(0))?,
        0
    );
    Ok(())
}

#[test]
#[ignore = "isolated #378 bound queue budgets"]
fn recovery378_queue_budgets() -> Result<()> {
    let limits: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../test-cases/fixtures/db/perf/budgets.json"
    )))?;
    let platform = limits["platforms"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["os"] == std::env::consts::OS)
        .unwrap();
    let keys = SessionKeys::from_urk([9; 32])?;
    for (size, cap) in [(65536, "sendableBytes"), (1048576, "oversizedBytes")] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("bound.db");
        let store = fixture(&path)?;
        store.begin_sync_epoch("fixture")?;
        for version in 1..=100 {
            capture(&store, "edited", version, size)?;
        }
        let offline = inventory(&store.connection)?;
        assert_eq!(offline["history"], 100);
        drop(store);
        let store = LocalStore::open_existing(&path)?;
        assert_eq!(inventory(&store.connection)?, offline);
        seal(&store, &keys)?;
        let peak = inventory(&store.connection)?;
        assert_eq!(peak["history"], 100);
        assert_eq!(store.sync_counts()?.0, 100);
        assert!(offline["live_bytes"].as_u64().unwrap() <= peak["live_bytes"].as_u64().unwrap());
        assert!(peak["live_bytes"].as_u64().unwrap() <= platform[cap].as_u64().unwrap());
        let before = allocation(&store.connection)?;
        let boundary = store.outgoing_boundary()?;
        let first = store.outgoing_through(boundary);
        let oversized = size == 1048576;
        if oversized {
            assert!(first
                .as_ref()
                .unwrap_err()
                .to_string()
                .contains("exceeds server batch limit"));
        }
        drop(store);
        let store = LocalStore::open_existing(&path)?;
        assert_eq!(inventory(&store.connection)?, peak);
        let mut sizes = Vec::new();
        if oversized {
            assert!(store
                .outgoing()
                .unwrap_err()
                .to_string()
                .contains("exceeds server batch limit"));
        } else {
            assert_eq!(
                serde_json::to_vec(&first?)?,
                serde_json::to_vec(&store.outgoing_through(boundary)?)?
            );
            let mut parent = None;
            let mut count = 0;
            loop {
                let items = store.outgoing_through(boundary)?;
                if items.is_empty() {
                    break;
                }
                let request = PushRequest {
                    epoch: "fixture".into(),
                    items,
                };
                let bytes = serde_json::to_vec(&request)?.len();
                assert!(bytes <= BATCH_BYTES.min(limits["batchBytes"].as_u64().unwrap() as usize));
                sizes.push(bytes);
                for (index, item) in request.items.iter().enumerate() {
                    assert_eq!(item.parent_op_id, parent);
                    parent = Some(item.op_id.clone());
                    let expected = queue_input("edited", count + index + 1, size);
                    assert_eq!(
                        MemoryEngine::open(&keys, &item.blob)?.content,
                        expected["content"]
                    );
                }
                assert_eq!(
                    applied(&store, &request.items, false, count)?,
                    request.items.len()
                );
                count += request.items.len();
                store.maintain_sync_storage()?;
                if count < 100 {
                    let retained: bool = store.connection.query_row(
                        "SELECT EXISTS(SELECT 1 FROM sync_outbox WHERE op_id=?1 AND state='applied')",
                        [&parent],|row|row.get(0))?;
                    assert!(retained);
                }
            }
            assert!(sizes.len() > 1);
            assert_eq!(count, 100);
        }
        store.maintain_sync_storage()?;
        let after = inventory(&store.connection)?;
        if oversized {
            assert_eq!(after, peak);
            assert_eq!(store.sync_counts()?.0, 100);
        } else {
            assert_eq!(after["history"], 0);
            assert_eq!(after["live_bytes"], limits["eligiblePostCleanupBytes"]);
        }
        println!(
            "QUEUE378 {}",
            json!({"size":size,"offline":offline,"peak":peak,"before":before,
            "after":after,"post_db":allocation(&store.connection)?,"batches":sizes})
        );
    }
    Ok(())
}
