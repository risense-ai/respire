#![cfg(test)]

//! Preview offline recovery and queue probes. Two independent bound SQLite stores and disposable HTTP peers.
use anyhow::Result;
use respire_app::transport::local::{LocalStore, StoreScope};
use respire_app::transport::protocol::{Change, Operation, PushRequest, Receipt};
use respire_app::{SessionKeys, StoredMemory};
use respire_protocol::LocalRecord;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

#[path = "offline_recovery/ledger.rs"]
mod ledger;
#[path = "offline_recovery/peer.rs"]
mod peer;
#[path = "offline_recovery/queue.rs"]
mod queue;
use ledger::*;
use peer::Peer;

fn device(root: &Path, name: &str) -> Result<(PathBuf, LocalStore)> {
    scoped_device(root, name, Some("synthetic"))
}

fn scoped_device(
    root: &Path,
    name: &str,
    destination: Option<&str>,
) -> Result<(PathBuf, LocalStore)> {
    let profile = root.join(name);
    std::fs::create_dir(&profile)?;
    let profile = profile.canonicalize()?;
    let path = profile.join("preview.db");
    let db = LocalStore::create_preview(&path)?;
    db.install_store_scope(
        &StoreScope {
            installation: profile.clone(),
            profile,
            database: path.canonicalize()?,
            generation: name.into(),
            space: "parent".into(),
            owner: "routing".into(),
        },
        destination,
    )?;
    Ok((path, db))
}

fn seal(db: &LocalStore, keys: &SessionKeys) -> Result<Vec<Operation>> {
    let boundary = db.outgoing_boundary()?;
    while let Some(item) = db.prepare_outbox_seal(keys, boundary)? {
        db.commit_outbox_seal(item)?;
    }
    db.outgoing()
}

#[test]
fn legacy_lost_reply_and_rejected_offline_delete_require_refetch() -> Result<()> {
    let root = tempfile::tempdir()?;
    let keys = SessionKeys::from_urk([41; 32])?;
    let (pa, a) = device(root.path(), "a")?;
    let (pb, b) = device(root.path(), "b")?;
    let mut peer = Peer::default();
    let seed = record(1, false);
    a.put_record(&seed)?;
    peer.lose_reply = true;
    assert!(peer.sync(&a, &keys).is_err());
    assert_eq!(peer.paths, ["/sync/capabilities", "/pull", "/push/batch"]);
    assert_eq!(a.outgoing()?.len(), 1);
    drop(a);
    let a = LocalStore::open_preview(&pa)?;
    assert_eq!(peer.sync(&a, &keys)?.pushed, 0);
    assert_eq!(peer.paths, ["/sync/capabilities", "/pull?since=0"]);
    assert_eq!(peer.sync(&b, &keys)?.protocol, 1);
    visible(&b, &seed)?;
    let delete = record(2, true);
    let edit = record(3, false);
    b.put_record(&delete)?;
    a.put_record(&edit)?;
    visible(&b, &delete)?;
    assert_eq!(peer.sync(&a, &keys)?.pushed, 1);
    assert_eq!(peer.sync(&b, &keys)?.pushed, 0);
    assert_eq!(
        peer.paths,
        [
            "/sync/capabilities",
            "/pull?since=1",
            "/push/batch",
            "/pull"
        ]
    );
    drop(b);
    let b = LocalStore::open_preview(&pb)?;
    let history = b.sync_history(Some("shared"))?;
    let rejected = history
        .iter()
        .find(|row| row["status"] == "legacy_rejected")
        .unwrap();
    wire(
        &keys,
        &serde_json::from_value(rejected["blob"].clone())?,
        &delete,
    )?;
    for db in [&a, &b] {
        visible(db, &edit)?;
        assert_eq!(db.sync_counts()?.0, 0);
    }
    replay(&keys, &peer, &[(&seed, "applied"), (&edit, "applied")])
}

#[test]
fn paged_offline_chains_lost_batch_duplicate_page_conflict_and_restore() -> Result<()> {
    let root = tempfile::tempdir()?;
    let keys = SessionKeys::from_urk([42; 32])?;
    let (pa, a) = device(root.path(), "a")?;
    let (pb, b) = device(root.path(), "b")?;
    let mut peer = Peer::v2("one");
    let seed = record(1, false);
    a.put_record(&seed)?;
    peer.sync(&a, &keys)?;
    peer.sync(&b, &keys)?;
    visible(&b, &seed)?;
    let mut expected = vec![(&seed, "applied")];
    let edits: Vec<_> = (2..=33).map(|n| record(n, n == 33)).collect();
    let rivals: Vec<_> = (34..=65).map(|n| record(n, false)).collect();
    for (left, right) in edits.iter().zip(&rivals) {
        a.put_record(left)?;
        b.put_record(right)?;
        visible(&a, left)?;
        visible(&b, right)?;
    }
    let queued = seal(&a, &keys)?;
    assert_eq!(queued.len(), edits.len());
    peer.lose_reply = true;
    assert!(peer.sync(&a, &keys).is_err());
    expected.extend(edits[..4].iter().map(|edit| (edit, "applied")));
    replay(&keys, &peer, &expected)?;
    drop((a, b));
    let a = LocalStore::open_preview(&pa)?;
    let b = LocalStore::open_preview(&pb)?;
    assert_eq!(json!(a.outgoing()?), json!(queued));
    assert_eq!(peer.sync(&a, &keys)?.pending, 0);
    assert_eq!(json!(&peer.attempts[1..5]), json!(&queued[..4]));
    assert_eq!(json!(&peer.attempts[5..]), json!(queued));
    expected.extend(edits[4..].iter().map(|edit| (edit, "applied")));
    replay(&keys, &peer, &expected)?;
    let deleted = edits.last().unwrap();
    visible(&a, deleted)?;
    visible(&b, rivals.last().unwrap())?;
    peer.interrupt_after = Some(4);
    assert!(peer
        .sync(&b, &keys)
        .unwrap_err()
        .to_string()
        .contains("503"));
    assert_eq!(peer.interrupt_after, None);
    drop(b);
    let b = LocalStore::open_preview(&pb)?;
    assert_eq!(b.meta_get("sync_v2_cursor")?.as_deref(), Some("4"));
    let checkpoint = b.sync_history(Some("shared"))?;
    for (i, edit) in edits[..3].iter().enumerate() {
        retained(&checkpoint, &keys, "one", 2 + i as i64, "applied", edit)?;
    }
    visible(&b, rivals.last().unwrap())?;
    let pending = b.outgoing()?;
    assert_eq!(pending.len(), rivals.len());
    assert_eq!(peer.sync(&b, &keys)?.pending, 0);
    assert_eq!(peer.paths[1], "/v2/pull?epoch=one&after=4");
    assert_eq!(json!(&peer.attempts[5 + queued.len()..]), json!(pending));
    expected.extend(rivals.iter().map(|edit| (edit, "conflict_saved")));
    replay(&keys, &peer, &expected)?;
    peer.sync(&a, &keys)?;
    let before_duplicate = b.sync_history(Some("shared"))?;
    peer.duplicate = true;
    assert_eq!(peer.sync(&b, &keys)?.pulled, 0);
    assert!(!peer.duplicate);
    assert_eq!(b.sync_history(Some("shared"))?, before_duplicate);
    drop((a, b));
    let a = LocalStore::open_preview(&pa)?;
    let b = LocalStore::open_preview(&pb)?;
    for db in [&a, &b] {
        visible(db, deleted)?;
        assert_eq!(db.meta_get("sync_v2_cursor")?.as_deref(), Some("65"));
        assert_eq!(db.sync_counts()?, (0, 32, 0));
        let history = db.sync_history(Some("shared"))?;
        for (i, edit) in rivals.iter().enumerate() {
            assert!(history
                .iter()
                .any(|row| row["rev"] == 34 + i && row["op_id"] == pending[i].op_id));
            retained(
                &history,
                &keys,
                "one",
                34 + i as i64,
                "conflict_saved",
                edit,
            )?;
        }
    }
    assert_eq!(
        b.restore_sync_version(&keys, None, Some(40), Some("one"))?,
        "shared"
    );
    let mut restored = record(40, false);
    let stamp = b.read_record("shared")?.unwrap().updated_at;
    assert!(stamp > deleted.updated_at);
    restored.updated_at = stamp.clone();
    restored.payload.updated_at = stamp;
    visible(&b, &restored)?;
    assert_eq!(peer.sync(&b, &keys)?.pushed, 1);
    peer.sync(&a, &keys)?;
    expected.push((&restored, "applied"));
    for db in [&a, &b] {
        visible(db, &restored)?;
        assert_eq!(peer.sync(db, &keys)?.pushed, 0);
        retained(
            &db.sync_history(Some("shared"))?,
            &keys,
            "one",
            40,
            "conflict_saved",
            &rivals[6],
        )?;
    }
    replay(&keys, &peer, &expected)
}

#[test]
fn negotiation_then_epoch_reset_fence_old_receipts_and_rebuild_lineage() -> Result<()> {
    let root = tempfile::tempdir()?;
    let keys = SessionKeys::from_urk([43; 32])?;
    let (pa, a) = device(root.path(), "a")?;
    let (pb, b) = device(root.path(), "b")?;
    let mut peer = Peer::default();
    let seed = record(1, false);
    a.put_record(&seed)?;
    peer.lose_reply = true;
    assert!(peer.sync(&a, &keys).is_err());
    replay(&keys, &peer, &[(&seed, "applied")])?;
    let parent = a.outgoing()?;
    let children = [record(2, false), record(3, false), record(4, false)];
    for edit in &children {
        a.put_record(edit)?;
    }
    // The V1 response arrives after the local writer has extended the chain.
    assert_eq!(a.acknowledge_legacy(&parent, &[true])?, 1);
    let legacy = seal(&a, &keys)?;
    assert_eq!(legacy.len(), 3);
    assert_eq!(legacy[0].parent_op_id.as_ref(), Some(&parent[0].op_id));
    for pair in legacy.windows(2) {
        assert_eq!(pair[1].parent_op_id.as_ref(), Some(&pair[0].op_id));
    }
    peer.epoch = "old";
    let err = peer
        .run(&a, &keys, Some(a.outgoing_boundary()?))
        .unwrap_err();
    assert!(err.is::<respire_app::sync::SyncBoundaryChanged>());
    assert_eq!(peer.paths, ["/sync/capabilities"]);
    let negotiated = a.outgoing()?;
    rebuilt(&pa, &legacy, &negotiated)?;
    assert!(a
        .acknowledge_legacy(&legacy, &[true; 3])
        .unwrap_err()
        .to_string()
        .contains("after V2"));
    drop(a);
    let a = LocalStore::open_preview(&pa)?;
    assert!(!a.begin_sync_epoch_requeued("old")?);
    assert_eq!(json!(a.outgoing()?), json!(negotiated));
    visible(&a, &children[2])?;
    peer.sync(&b, &keys)?;
    visible(&b, &seed)?;
    // The upgraded peer already has a legacy head. Baseless children conflict.
    peer.lose_reply = true;
    assert!(peer.sync(&a, &keys).is_err());
    assert_eq!(json!(peer.attempts), json!(negotiated));
    assert_eq!(peer.events.len(), 4);
    assert!(peer.events[0].op_id.is_none());
    wire(&keys, &peer.events[0].blob, &seed)?;
    for (i, event) in peer.events[1..].iter().enumerate() {
        assert_eq!(event.status, "conflict_saved");
        assert_eq!(event.op_id.as_ref(), Some(&negotiated[i].op_id));
        wire(&keys, &event.blob, &children[i])?;
    }
    peer.sync(&b, &keys)?;
    let conflicts = b.sync_history(Some("shared"))?;
    for (i, child) in children.iter().enumerate() {
        retained(
            &conflicts,
            &keys,
            "old",
            i as i64 + 2,
            "conflict_saved",
            child,
        )?;
    }
    let mut next = Peer::v2("new");
    for db in [&a, &b] {
        let error = next.sync(db, &keys).unwrap_err();
        assert!(error.to_string().contains("epoch changed"));
        assert_eq!(next.paths, ["/sync/capabilities"]);
        assert_eq!(db.meta_get("sync_v2_epoch")?.as_deref(), Some("old"));
    }
    assert_eq!(json!(a.outgoing()?), json!(negotiated));
    for db in [&a, &b] {
        db.reset_sync_snapshot(&keys)?;
        for key in [
            "sync_v2_epoch",
            "sync_v2_cursor",
            "sync_v2_snapshot_done",
            "sync_v2_snapshot_cursor",
        ] {
            assert_eq!(db.meta_get(key)?, None);
        }
        retained(
            &db.sync_history(Some("shared"))?,
            &keys,
            "old",
            1,
            "reset_saved",
            &seed,
        )?;
    }
    let reset = a.outgoing()?;
    rebuilt(&pa, &negotiated, &reset)?;
    assert!(reset
        .iter()
        .all(|new| legacy.iter().all(|old| old.op_id != new.op_id)));
    drop((a, b));
    let a = LocalStore::open_preview(&pa)?;
    let b = LocalStore::open_preview(&pb)?;
    assert_eq!(a.acknowledge(&negotiated, &peer.receipts, false)?, 0);
    assert_eq!(json!(a.outgoing()?), json!(reset));
    assert_eq!(a.sync_counts()?.0, 3);
    visible(&a, &children[2])?;
    next.sync(&b, &keys)?;
    assert_eq!(next.sync(&a, &keys)?.pushed, 3);
    assert_eq!(json!(next.attempts), json!(reset));
    assert_eq!(a.acknowledge(&negotiated, &peer.receipts, false)?, 0);
    for db in [&a, &b] {
        assert_eq!(next.sync(db, &keys)?.pending, 0);
        visible(db, &children[2])?;
        retained(
            &db.sync_history(Some("shared"))?,
            &keys,
            "old",
            1,
            "reset_saved",
            &seed,
        )?;
    }
    let conflicts = b.sync_history(Some("shared"))?;
    for (i, child) in children.iter().enumerate() {
        retained(
            &conflicts,
            &keys,
            "old",
            i as i64 + 2,
            "conflict_saved",
            child,
        )?;
    }
    let expected: Vec<_> = children.iter().map(|edit| (edit, "applied")).collect();
    replay(&keys, &next, &expected)
}
