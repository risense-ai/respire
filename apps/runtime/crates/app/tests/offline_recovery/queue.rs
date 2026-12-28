#![cfg(test)]

//! Run explicitly with --ignored --nocapture --test-threads=1 on isolated profiles.
use super::*;
use respire_app::sync::SyncControl;
use respire_app::transport::protocol::{BATCH_BYTES, PUSH_ITEMS};
use rusqlite::{Connection, OpenFlags};
use sha2::{Digest, Sha256};
use std::cell::OnceCell;

#[path = "../../../storage/src/transport/local/scoped_metadata/benchmark/queue_metrics.rs"]
mod metrics;
use metrics::{allocation, inventory, queue_input};

const BUDGETS: &str = include_str!("../../../../../../test-cases/fixtures/db/perf/budgets.json");
const BASELINE: &str = include_str!("../../../../../../test-cases/fixtures/db/perf/windows.jsonl");

// The frozen live queue metric is dbstat payload for sync_outbox. Also sample
// incoming echo copies before sync maintenance and the retained canonical head.
fn copies(db: &Connection) -> Result<Value> {
    let mut bytes = json!({});
    for table in ["sync_outbox", "sync_inbox", "sync_remote_heads"] {
        let payload: i64 = db.query_row(
            "SELECT sum(payload) FROM dbstat WHERE name=?1",
            [table],
            |row| row.get(0),
        )?;
        bytes[table] = json!(payload);
    }
    Ok(bytes)
}

struct Observe {
    db: Connection,
    sealed: OnceCell<Value>,
    before_cleanup: OnceCell<Value>,
}

impl SyncControl for Observe {
    fn progress(&self, phase: &str) {
        match phase {
            "capabilities" => {
                self.sealed.set(inventory(&self.db).unwrap()).unwrap();
            }
            "verify" => {
                self.before_cleanup.set(copies(&self.db).unwrap()).unwrap();
            }
            _ => {}
        }
    }

    fn local<T>(&self, action: impl FnOnce() -> Result<T>) -> Result<T> {
        action()
    }
    fn remote<T>(&self, action: impl FnOnce() -> Result<T>) -> Result<T> {
        action()
    }
}

fn probe(cohort: &str) -> Result<()> {
    let limits: Value = serde_json::from_str(BUDGETS)?;
    let platform = limits["platforms"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["os"] == std::env::consts::OS)
        .unwrap();
    let baseline = BASELINE
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["cohort"] == cohort)
        .unwrap();
    let size = baseline["body_bytes"].as_u64().unwrap() as usize;
    let bound = cohort != "unbound";
    let sendable = cohort == "sendable";
    let cap = &platform[if sendable {
        "sendableBytes"
    } else {
        "oversizedBytes"
    }];
    assert_eq!(size, if sendable { 65536 } else { 1048576 });
    let keys = SessionKeys::from_urk([9; 32])?;
    let root = tempfile::tempdir()?;
    let (path, db) = scoped_device(root.path(), cohort, bound.then_some("synthetic"))?;
    if bound {
        db.begin_sync_epoch("fixture")?;
    }
    let mut hash = Sha256::new();
    for version in 1..=100 {
        let input = queue_input("edited", version, size);
        hash.update(serde_json::to_vec(&input)?);
        let edit = LocalRecord::from_entry(&serde_json::from_value(input)?, "fixture");
        db.put_record(&edit)?;
        assert_eq!(db.sync_counts()?.0, if bound { version as i64 } else { 0 });
    }
    let fixture = hex::encode(hash.finalize());
    assert_eq!(baseline["sha256"], fixture);
    let reader = || Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY);
    let offline = inventory(&reader()?)?;
    let before = allocation(&reader()?)?;
    drop(db);
    let db = LocalStore::open_preview(&path)?;
    let read = reader()?;
    assert_eq!(inventory(&read)?, offline);
    assert_eq!(
        offline["history"],
        if bound {
            json!(100)
        } else {
            limits["unboundCloudOperations"].clone()
        }
    );
    let mut peer = Peer::v2("fixture");
    peer.push_items = Some(PUSH_ITEMS);
    let observe = Observe {
        db: read,
        sealed: OnceCell::new(),
        before_cleanup: OnceCell::new(),
    };
    let mut errors = Vec::new();
    if bound {
        let result = peer.controlled(&db, &keys, None, &observe);
        if sendable {
            let stats = result?;
            assert_eq!(
                (
                    stats.pushed,
                    stats.pending,
                    stats.conflicts,
                    stats.undecodable
                ),
                (100, 0, 0, 0)
            );
            assert_eq!(peer.events.len(), 100);
            assert_eq!(peer.receipts.len(), 100);
            assert_eq!(peer.attempts.len(), 100);
            assert!(peer.batch_bytes.len() > 1);
            let mut previous = None;
            for (i, op) in peer.attempts.iter().enumerate() {
                assert_eq!(op.parent_op_id.as_ref(), previous);
                previous = Some(&op.op_id);
                let input = queue_input("edited", i + 1, size);
                let expected = LocalRecord::from_entry(&serde_json::from_value(input)?, "fixture");
                wire(&keys, &op.blob, &expected)?;
                assert_eq!(peer.receipts[i].status, "applied");
                assert_eq!(peer.receipts[i].op_id, op.op_id);
            }
        } else {
            errors.push(result.unwrap_err().to_string());
            assert_eq!(inventory(&observe.db)?, *observe.sealed.get().unwrap());
        }
    }
    drop(observe.db);
    drop(db);
    let db = LocalStore::open_preview(&path)?;
    let read = reader()?;
    let sealed = if bound {
        observe.sealed.get().unwrap()
    } else {
        &offline
    };
    assert_eq!(sealed["history"], offline["history"]);
    if cohort == "oversized" {
        assert_eq!(inventory(&read)?, *sealed);
        errors.push(peer.sync(&db, &keys).unwrap_err().to_string());
        assert!(errors
            .iter()
            .all(|error| error.contains("exceeds server batch limit")));
        assert_eq!(db.sync_counts()?.0, 100);
    }
    if !sendable {
        assert!(
            peer.attempts.is_empty() && peer.receipts.is_empty() && peer.batch_bytes.is_empty()
        );
        assert_eq!(inventory(&read)?, *sealed);
    }
    let final_edit = LocalRecord::from_entry(
        &serde_json::from_value(queue_input("edited", 100, size))?,
        "fixture",
    );
    visible(&db, &final_edit)?;
    let after = inventory(&read)?;
    let retained = copies(&read)?;
    let history = if sendable {
        db.sync_history(Some("edited"))?.len()
    } else {
        after["history"].as_u64().unwrap() as usize
    };
    let outbox_peak = offline["live_bytes"]
        .as_u64()
        .unwrap()
        .max(sealed["live_bytes"].as_u64().unwrap());
    // The peer echoes each accepted operation. Both queues still own full
    // bodies at verify. The canonical remote head survives as separate history.
    let peak = if sendable {
        let echo = observe.before_cleanup.get().unwrap();
        let outgoing = echo["sync_outbox"].as_u64().unwrap();
        let incoming = echo["sync_inbox"].as_u64().unwrap();
        outbox_peak.max(outgoing + incoming)
    } else {
        outbox_peak
    };
    let capacity = cap.as_u64().unwrap();
    let batch_limit = BATCH_BYTES.min(limits["batchBytes"].as_u64().unwrap() as usize);
    println!(
        "PERF410 {}",
        json!({
            "cohort":cohort,"body_bytes":size,"sha256":fixture,"baseline":limits["baseline"],
            "os":std::env::consts::OS,"arch":std::env::consts::ARCH,"sqlite":rusqlite::version(),
            "offline":offline,"before":before,"sealed":sealed,"outbox_peak_bytes":outbox_peak,
            "peak_bytes":peak,"cap_bytes":capacity,"excess_bytes":peak.saturating_sub(capacity),
            "batch_bytes":peer.batch_bytes,"batch_limit":batch_limit,"receipts":peer.receipts.len(),
            "errors":errors,"before_cleanup":observe.before_cleanup.get(),"after":after,
            "post_db":allocation(&read)?,"retained":retained,"retained_history":history
        })
    );
    assert!(outbox_peak <= capacity);
    assert!(peer
        .batch_bytes
        .iter()
        .all(|n| (1..=batch_limit).contains(n)));
    if sendable {
        assert_eq!(after["live_bytes"], limits["eligiblePostCleanupBytes"]);
        assert_eq!(after["history"], 0);
        assert_eq!(retained["sync_inbox"], 0);
        assert_eq!(history, 1);
    }
    assert!(
        peak <= capacity,
        "{cohort} live inbox + outbox: {peak} bytes exceeds #365 cap {capacity}"
    );
    Ok(())
}

#[test]
#[ignore = "isolated #410 100 x 64 KiB V2 queue"]
fn sendable() -> Result<()> {
    probe("sendable")
}

#[test]
#[ignore = "isolated #410 100 x 1 MiB bound queue"]
fn oversized() -> Result<()> {
    probe("oversized")
}

#[test]
#[ignore = "isolated #410 100 x 1 MiB local-only control"]
fn unbound() -> Result<()> {
    probe("unbound")
}
