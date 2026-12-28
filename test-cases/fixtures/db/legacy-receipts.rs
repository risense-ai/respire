//! Inject V1 receipts at the #359 storage boundary, without a server.
use anyhow::{Context, Result};
use respire_storage::{
    transport::{local::LocalStore, protocol::Receipt, MemoryTransport},
    MemoryEngine, MemoryEntry, SessionKeys,
};
use serde_json::json;

fn main() -> Result<()> {
    let root =
        tempfile::tempdir_in(std::env::var_os("RSRS_DATA_DIR").context("isolated data dir")?)?;
    let path = root.path().join("legacy.db");
    let keys = SessionKeys::from_urk([9; 32])?;
    let mut entry: MemoryEntry = serde_json::from_value(json!({
        "id":"child", "kind":"Context", "tags":[], "title":"original",
        "user":"fixture", "computer":"test", "project":"sync", "content":"\u{754c}".repeat(501),
        "created_at":"2026-01-01T00:00:00Z", "updated_at":"2026-01-01T00:00:01Z",
        "emotion":0.5, "parent_id":""
    }))?;
    let store = LocalStore::open(&path)?;
    store.put(&MemoryEngine::seal_for_indexing(&keys, &entry, "fixture")?)?;
    let first = store.outgoing()?;
    assert_eq!(first.len(), 1);
    entry.title = "edited".into();
    entry.updated_at = "2026-01-01T00:00:02Z".into();
    let edited = MemoryEngine::seal_for_indexing(&keys, &entry, "fixture")?;
    store.put(&edited)?;
    store.put(&MemoryEngine::reseal_parent(
        &keys,
        &edited,
        "parent",
        "2026-01-01T00:00:03Z",
    )?)?;
    let pending = store.outgoing()?;
    assert_eq!(pending.len(), 3);
    for pair in pending.windows(2) {
        assert_eq!(pair[1].parent_op_id.as_ref(), Some(&pair[0].op_id));
    }
    for (op, (title, parent)) in
        pending
            .iter()
            .zip([("original", ""), ("edited", ""), ("edited", "parent")])
    {
        let raw: serde_json::Value =
            serde_json::from_str(&keys.decrypt_content(&op.blob.ciphertext, &op.blob.nonce)?)?;
        assert_eq!(raw["title"], title);
        assert_eq!(raw["content"], entry.content);
        assert_eq!(raw["parent_id"], parent);
    }
    drop(store);
    let store = LocalStore::open(&path)?;
    assert_eq!(
        serde_json::to_vec(&store.outgoing()?)?,
        serde_json::to_vec(&pending)?
    );
    assert!(store.acknowledge(&first, &[], true).is_err());
    let rejected = |op_id: String| Receipt {
        op_id,
        status: "legacy_rejected".into(),
        stored_rev: 0,
        head_rev: 0,
    };
    assert_eq!(
        store.acknowledge(&first, &[rejected(first[0].op_id.clone())], true)?,
        0
    );
    assert_eq!(store.all_dirty()?.len(), 1);
    store.maintain_sync_storage()?;
    assert_eq!(store.sync_history(None)?.len(), 3);
    let remaining = store.outgoing()?;
    assert_eq!(
        serde_json::to_vec(&remaining)?,
        serde_json::to_vec(&pending[1..])?
    );
    let receipts: Vec<_> = remaining
        .iter()
        .map(|op| rejected(op.op_id.clone()))
        .collect();
    assert_eq!(store.acknowledge(&remaining, &receipts, true)?, 0);
    assert!(store.all_dirty()?.is_empty());
    assert!(store.outgoing()?.is_empty());
    let history = store.sync_history(None)?;
    assert_eq!(history.len(), 3);
    assert!(history.iter().all(|row| row["status"] == "legacy"));
    assert_eq!(history[0]["op_id"], pending[2].op_id);
    // Simulate maintenance between rejection and winner refetch.
    store.maintain_sync_storage()?;
    assert_eq!(store.sync_history(None)?, history[1..]);
    drop(store);
    let store = LocalStore::open(&path)?;
    assert_eq!(store.all(true)?[0].ciphertext, pending[2].blob.ciphertext);
    entry.title = "remote winner".into();
    entry.updated_at = "2026-01-01T00:00:04Z".into();
    let winner = MemoryEngine::seal_for_indexing(&keys, &entry, "fixture")?;
    assert_eq!(store.apply_legacy(&keys, vec![winner], 4)?, 1);
    assert_eq!(
        MemoryEngine::open(&keys, &store.all(true)?[0])?.title,
        entry.title
    );
    assert_eq!(store.sync_history(None)?, history[1..]);
    assert!(store.outgoing()?.is_empty());
    println!(
        "restart=3 rejected_parent_pending=2 rejected_head_dirty=0 history_after_maintenance=2"
    );
    Ok(())
}
