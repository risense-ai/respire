#![cfg(test)]

use super::*;
use respire_protocol::LocalRecord;
use serde_json::json;

fn record(id: &str) -> Result<LocalRecord> {
    Ok(LocalRecord {
        id: id.into(),
        user: "routing".into(),
        deleted: false,
        updated_at: "2026-10-01T00:00:00Z".into(),
        payload: serde_json::from_value(json!({
            "kind": "context", "title": id, "content": "x".repeat(512) + "tail",
            "tags": "a,b", "user": "author", "computer": "host", "project": "p",
            "created_at": "created", "updated_at": "inner", "emotion": 0.25,
            "parent_id": "parent"
        }))?,
    })
}

#[test]
fn legacy_structured_rollback_echo_and_tombstone() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = LocalStore::open(&dir.path().join("preview.db"))?;
    store.install_structured_source()?;
    store.install_structured_capture()?;
    let keys = SessionKeys::from_urk([17; 32])?;
    let edit = record("local")?;
    store.put_bound_record(&edit)?;
    let seal = store.prepare_outbox_seal(&keys, store.outgoing_boundary()?)?.unwrap();
    store.commit_outbox_seal(seal)?;
    let echo = store.outgoing()?.remove(0).blob;
    store.meta_set("sync_cursor", "3")?;
    let remote = MemoryEngine::seal_record(&keys, record("remote")?)?;
    let mut corrupt = remote.clone();
    corrupt.nonce = "invalid".into();
    let revision = store.memory_revision()?;
    assert!(store
        .apply_legacy(&keys, vec![echo.clone(), corrupt, remote.clone()], 6)
        .is_err());
    assert_eq!(store.memory_revision()?, revision);
    assert_eq!(store.legacy_fetch_cursor()?, Some(3));
    assert_eq!(store.sync_counts()?, (1, 0, 0));
    assert!(store.read_record("remote")?.is_none());
    store.apply_legacy(&keys, vec![echo, remote.clone()], 6)?;
    assert_eq!(store.sync_counts()?, (0, 0, 0));
    let received = store.read_record("remote")?.unwrap();
    assert!(received.payload.content.ends_with("tail"));
    assert_eq!(received.payload.updated_at, "inner");
    assert_eq!(received.payload.parent_id, "parent");
    let mut stale = remote.clone();
    stale.updated_at = "2025-01-01T00:00:00Z".into();
    assert_eq!(store.apply_legacy(&keys, vec![stale], 7)?, 0);
    let mut tomb = StoredMemory::new_pending("remote".into(), "routing".into());
    tomb.updated_at = "2026-11-01T00:00:00Z".into();
    tomb.deleted = true;
    store.apply_legacy(&keys, vec![tomb], 8)?;
    assert!(store.read_record("remote")?.is_none());
    assert_eq!(store.sync_counts()?, (0, 0, 0));
    assert!(store.apply_legacy(&keys, vec![remote], 7).is_err());
    assert_eq!(store.legacy_fetch_cursor()?, Some(8));
    Ok(())
}

#[test]
fn legacy_rejection_cannot_clear_a_newer_edit_or_replay_as_success() -> Result<()> {
    use crate::transport::MemoryTransport;
    let dir = tempfile::tempdir()?;
    let store = LocalStore::open(&dir.path().join("late.db"))?;
    let keys = SessionKeys::from_urk([18; 32])?;
    let original = MemoryEngine::seal_record(&keys, record("entry")?)?;
    store.put(&original)?;
    let batch = store.outgoing()?;
    let mut newer = record("entry")?;
    newer.updated_at = "2026-12-01T00:00:00Z".into();
    newer.payload.content = "concurrent edit".into();
    let edited = MemoryEngine::seal_record(&keys, newer)?;
    store.put(&edited)?;
    assert!(store.acknowledge_legacy(&batch, &[]).is_err());
    assert_eq!(store.outgoing()?.len(), 2);
    assert_eq!(store.acknowledge_legacy(&batch, &[false])?, 0);
    assert_eq!(store.acknowledge_legacy(&batch, &[true])?, 0);
    let winner = MemoryEngine::seal_record(&keys, record("entry")?)?;
    assert_eq!(store.apply_legacy(&keys, vec![winner], 1)?, 0);
    assert_eq!(store.all_dirty()?[0].ciphertext, edited.ciphertext);
    let pending = store.outgoing()?;
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].blob.ciphertext, edited.ciphertext);
    assert_eq!(
        store.sync_history(Some("entry"))?[1]["status"],
        "legacy_rejected"
    );
    Ok(())
}
