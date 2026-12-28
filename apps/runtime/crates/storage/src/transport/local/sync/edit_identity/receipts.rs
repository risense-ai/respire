#![cfg(test)]

use super::*;

fn reply(op: &Operation, status: &str) -> Receipt {
    Receipt {
        op_id: op.op_id.clone(),
        status: status.into(),
        stored_rev: 1,
        head_rev: 1,
    }
}

fn receive(store: &LocalStore, op: &Operation, status: &str, legacy: bool) -> Result<usize> {
    store.acknowledge(std::slice::from_ref(op), &[reply(op, status)], legacy)
}

#[test]
fn delayed_and_duplicate_receipts_protect_recreated_heads() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("aba.db");
    let store = LocalStore::open(&path)?;
    for value in ["A", "B", "A"] {
        edit(&store, "x", value, true)?;
    }
    let sent = store.outgoing()?;
    drop(store);
    let store = LocalStore::open(&path)?;
    confirm(&store, &sent[0], false)?;
    assert_eq!(store.all_dirty()?.len(), 1);
    assert_eq!(receive(&store, &sent[0], "applied", false)?, 0);
    assert_eq!(store.outgoing()?.len(), 2);
    edit(&store, "x", "", true)?;
    confirm(&store, &sent[2], false)?;
    assert!(store.all_dirty()?[0].deleted);
    let tomb = store.outgoing()?.pop().unwrap();
    edit(&store, "x", "A", true)?;
    confirm(&store, &tomb, false)?;
    store.prune_sync_history()?;
    drop(store);
    let store = LocalStore::open(&path)?;
    assert_eq!(receive(&store, &sent[2], "applied", false)?, 0);
    assert_eq!(store.all_dirty()?.len(), 1);
    let remaining = store.outgoing()?;
    assert_eq!(remaining.len(), 2);
    assert_eq!(remaining[0].op_id, sent[1].op_id);
    confirm(&store, &remaining[1], false)?;
    assert!(store.all_dirty()?.is_empty());
    store.prune_sync_history()?;
    drop(store);
    let store = LocalStore::open(&path)?;
    store.connection.execute_batch(
        "CREATE TEMP TRIGGER forbid_clean_update BEFORE UPDATE OF dirty ON memories
         BEGIN SELECT RAISE(ABORT, 'rewrote clean head'); END;",
    )?;
    confirm(&store, &sent[1], false)?;
    assert!(store.outgoing()?.is_empty());
    Ok(())
}

#[test]
fn invalid_batch_rolls_back_prior_receipts() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = LocalStore::open(&dir.path().join("invalid.db"))?;
    edit(&store, "x", "A", true)?;
    edit(&store, "y", "B", true)?;
    let mut sent = store.outgoing()?;
    let original = serde_json::to_vec(&sent)?;
    let good = [reply(&sent[0], "applied"), reply(&sent[1], "applied")];
    assert!(store.acknowledge(&sent, &good[..1], false).is_err());
    for (legacy, bad) in [
        (false, reply(&sent[0], "applied")),
        (false, reply(&sent[1], "unknown")),
        (false, reply(&sent[1], "legacy_rejected")),
        (true, reply(&sent[1], "conflict_saved")),
    ] {
        let receipts = [reply(&sent[0], "applied"), bad];
        assert!(store.acknowledge(&sent, &receipts, legacy).is_err());
    }
    sent[1].blob.id = "x".into();
    assert!(store.acknowledge(&sent, &good, false).is_err());
    assert_eq!(serde_json::to_vec(&store.outgoing()?)?, original);
    assert_eq!(store.all_dirty()?.len(), 2);
    Ok(())
}

#[test]
fn saved_conflicts_and_rejections_survive_cleanup_and_replay() -> Result<()> {
    let dir = tempfile::tempdir()?;
    for (legacy, status) in [(true, "legacy_rejected"), (false, "conflict_saved")] {
        let path = dir.path().join(status);
        let store = LocalStore::open(&path)?;
        edit(&store, "x", "original", true)?;
        let op = store.outgoing()?.remove(0);
        assert_eq!(receive(&store, &op, status, legacy)?, 0);
        assert!(store.all_dirty()?.is_empty());
        assert!(store.outgoing()?.is_empty());
        store.prune_sync_history()?;
        drop(store);
        let store = LocalStore::open(&path)?;
        assert_eq!(receive(&store, &op, "applied", legacy)?, 0);
        let retained: (String, String) = store.connection.query_row(
            "SELECT state,ciphertext FROM sync_outbox WHERE op_id=?1",
            [&op.op_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        assert_eq!(retained, (status.into(), "original".into()));
    }
    Ok(())
}

#[test]
fn rejected_legacy_parent_requeues_child_and_old_receipt_is_inert() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("legacy.db");
    let store = LocalStore::open(&path)?;
    edit(&store, "x", "A", true)?;
    edit(&store, "x", "B", true)?;
    let sent = store.outgoing()?;
    assert_eq!(receive(&store, &sent[0], "legacy_rejected", true)?, 0);
    assert!(store.begin_sync_epoch_requeued("v2")?);
    let replacement = store.outgoing()?.remove(0);
    assert_ne!(replacement.op_id, sent[1].op_id);
    assert!(replacement.parent_op_id.is_none());
    store.prune_sync_history()?;
    drop(store);
    let store = LocalStore::open(&path)?;
    let stale = receive(&store, &sent[1], "applied", true).unwrap_err();
    assert!(stale.to_string().contains("V1 response after V2 negotiation"));
    assert_eq!(store.all_dirty()?.len(), 1);
    assert_eq!(store.outgoing()?[0].op_id, replacement.op_id);
    confirm(&store, &replacement, false)?;
    Ok(())
}

#[test]
fn suppressed_transition_cannot_clear_dirty_or_count_delivery() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = LocalStore::open(&dir.path().join("guard.db"))?;
    edit(&store, "x", "A", true)?;
    let op = store.outgoing()?.remove(0);
    store.connection.execute_batch(
        "CREATE TEMP TRIGGER skip_transition BEFORE UPDATE OF state ON sync_outbox
         BEGIN SELECT RAISE(IGNORE); END;",
    )?;
    assert!(receive(&store, &op, "applied", false).is_err());
    assert_eq!(store.all_dirty()?.len(), 1);
    assert_eq!(store.outgoing()?[0].op_id, op.op_id);
    Ok(())
}

#[test]
fn orphan_pending_receipt_aborts_batch_and_retry_until_repaired() -> Result<()> {
    let dir = tempfile::tempdir()?;
    for legacy in [true, false] {
        let path = dir.path().join(if legacy { "v1.db" } else { "v2.db" });
        let store = LocalStore::open(&path)?;
        edit(&store, "x", "A", true)?;
        edit(&store, "y", "B", true)?;
        let sent = store.outgoing()?;
        let receipts = [reply(&sent[0], "applied"), reply(&sent[1], "applied")];
        if !legacy {
            // Also orphan an ancestor whose head comparison would be false.
            edit(&store, "y", "newer", true)?;
        }
        store
            .connection
            .execute("DELETE FROM memories WHERE id='y'", [])?;
        let original = serde_json::to_vec(&store.outgoing()?)?;
        drop(store);

        for _ in 0..2 {
            let store = LocalStore::open(&path)?;
            let batch = store.outgoing()?;
            assert_eq!(serde_json::to_vec(&batch)?, original);
            let error = store
                .acknowledge(&batch[..sent.len()], &receipts, legacy)
                .unwrap_err();
            assert!(error.to_string().contains("missing memory"));
            assert_eq!(serde_json::to_vec(&store.outgoing()?)?, original);
            assert_eq!(store.all_dirty()?[0].id, "x");
        }

        let store = LocalStore::open(&path)?;
        edit(&store, "y", "C", true)?;
        assert_eq!(store.acknowledge(&sent, &receipts, legacy)?, 2);
        assert_eq!(store.outgoing()?.len(), if legacy { 1 } else { 2 });
        assert_eq!(store.all_dirty()?[0].ciphertext, "C");
        store
            .connection
            .execute("DELETE FROM memories WHERE id='x'", [])?;
        assert_eq!(store.acknowledge(&sent, &receipts, legacy)?, 0);
    }
    Ok(())
}
