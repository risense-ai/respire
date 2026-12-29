#![cfg(test)]

//! Read-only classification within one admitted store. A newer unsealed edit
//! also owns the head, even though it cannot appear in a submitted batch.
use super::*;
use crate::transport::local::store_scope::tests::{fixture, record};
use rusqlite::OptionalExtension;

const RECEIPT_LOOKUP: &str = "SELECT o.seq, o.id=?2, CASE WHEN m.dirty IN (0,1) THEN m.dirty=1 AND o.seq=(
    SELECT h.seq FROM sync_outbox h WHERE h.id=o.id ORDER BY h.seq DESC LIMIT 1
) END FROM sync_outbox o LEFT JOIN memories m ON m.id=o.id
WHERE o.op_id=?1 AND o.state='pending'";

fn classify(store: &LocalStore, op: &Operation) -> Result<Option<(i64, bool)>> {
    let row = store.connection.query_row(
        RECEIPT_LOOKUP, params![op.op_id, op.blob.id],
        |row| Ok((row.get(0)?, row.get::<_, bool>(1)?, row.get::<_, Option<bool>>(2)?)),
    ).optional()?;
    match row {
        None => Ok(None),
        Some((_, false, _)) => bail!("sync ack object mismatch"),
        Some((_, _, None)) => bail!("missing or invalid memory for pending operation"),
        Some((seq, true, Some(current))) => Ok(Some((seq, current))),
    }
}

#[test]
fn equal_time_edits_and_recreation_choose_the_latest_capture_across_restart() -> Result<()> {
    let (_dir, store, scope) = fixture()?;
    store.install_store_scope(&scope, Some("https://fixture.invalid"))?;
    let keys = SessionKeys::from_urk([19; 32])?;
    let mut edit = record("entry")?;
    // Start with a wire-supported fixture. Unknown fields must stay local.
    edit.payload.unknown_fields = Default::default();
    let original = edit.payload.content.clone();
    let mut submitted = Vec::new();
    for (index, (deleted, content)) in [
        (false, &original[..]), (false, "B"), (false, &original),
        (true, &original), (false, &original),
    ].into_iter().enumerate() {
        edit.deleted = deleted;
        edit.payload.content = content.into();
        store.put_record(&edit)?;
        for (prior, op) in submitted.iter().enumerate() {
            assert_eq!(classify(&store, op)?, Some((prior as i64 + 1, false)));
        }
        let seq = index as i64 + 1;
        store.commit_outbox_seal(store.prepare_outbox_seal(&keys, seq)?.unwrap())?;
        let mut sent = store.outgoing()?;
        assert_eq!(sent.len(), index + 1);
        let op = sent.pop().unwrap();
        assert_eq!(op.blob.updated_at, edit.updated_at);
        assert_eq!(op.blob.deleted, deleted);
        assert_eq!(classify(&store, &op)?, Some((seq, true)));
        submitted.push(op);
    }
    let revision = store.memory_revision()?;
    drop(store);
    let store = LocalStore::open_existing(&scope.database)?;
    assert_eq!(serde_json::to_vec(&store.outgoing()?)?, serde_json::to_vec(&submitted)?);
    for (i, op) in submitted.iter().enumerate() {
        assert_eq!(classify(&store, op)?, Some((i as i64 + 1, i == 4)));
    }
    let mut wrong = submitted.pop().unwrap();
    wrong.blob.id = "other".into();
    assert!(classify(&store, &wrong).is_err());
    assert_eq!(store.memory_revision()?, revision);
    Ok(())
}

#[test]
fn unbound_edits_create_no_identity_until_binding_captures_the_winner() -> Result<()> {
    let (_dir, store, scope) = fixture()?;
    store.install_store_scope(&scope, None)?;
    let mut edit = record("unbound")?;
    edit.payload.unknown_fields = Default::default();
    for body in ["A", "B", "latest"] {
        edit.payload.content = body.into();
        store.put_record(&edit)?;
    }
    drop(store);
    let store = LocalStore::open_existing(&scope.database)?;
    assert!(!store.connection.prepare("SELECT 1 FROM sync_outbox")?.exists([])?);
    assert_eq!(store.bind_after_pull(&scope, "owner", "https://fixture.invalid", &Default::default())?, 1);
    let keys = SessionKeys::from_legacy_urk([17; 32])?;
    store.commit_outbox_seal(store.prepare_outbox_seal(&keys, 1)?.unwrap())?;
    let sent = store.outgoing()?;
    assert_eq!(sent.len(), 1);
    assert_eq!(classify(&store, &sent[0])?, Some((1, true)));
    let blob = &sent[0].blob;
    let plain = keys.decrypt_content(&blob.ciphertext, &blob.nonce)?;
    assert_eq!(serde_json::from_str::<serde_json::Value>(&plain)?["content"], "latest");
    Ok(())
}

#[test]
fn unsupported_successor_stays_authoritative_when_sealing_fails() -> Result<()> {
    let (_dir, store, scope) = fixture()?;
    store.install_store_scope(&scope, Some("https://fixture.invalid"))?;
    let keys = SessionKeys::from_urk([19; 32])?;
    let future = record("entry")?;
    let mut first = record("entry")?;
    first.payload.unknown_fields = Default::default();
    store.put_record(&first)?;
    store.commit_outbox_seal(store.prepare_outbox_seal(&keys, 1)?.unwrap())?;
    let sent = store.outgoing()?.remove(0);
    store.put_record(&future)?;
    let raw = || store.connection.query_row(
        "SELECT local_payload FROM sync_outbox WHERE seq=2 AND state='unsealed'",
        [], |row| row.get::<_, Vec<u8>>(0),
    );
    let before = raw()?;
    assert!(store.prepare_outbox_seal(&keys, 2).is_err());
    assert_eq!(raw()?, before);
    assert_eq!(classify(&store, &sent)?, Some((1, false)));
    assert_eq!(serde_json::from_slice::<serde_json::Value>(&before)?["future"]["nested"][1], 2);
    Ok(())
}

#[test]
fn sealed_legacy_parent_negotiation_and_reset_replace_identity_but_retry_does_not() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("legacy.db");
    let mut store = LocalStore::open(&path)?;
    // Fixed opaque fixture fields exercise the shipped capture and selector.
    for value in ["parent", "child", "head"] {
        let mut row = StoredMemory::new_pending("x".into(), "owner".into());
        row.updated_at = "2026-09-19T00:00:00.001Z".into();
        row.ciphertext = value.into();
        row.nonce = "fixture".into();
        assert!(store.put_inner_policy(&row, true, true)?);
    }
    let parent = store.outgoing()?.remove(0);
    let receipt = Receipt {
        op_id: parent.op_id.clone(), status: "applied".into(), stored_rev: 1, head_rev: 1,
    };
    assert_eq!(store.acknowledge(std::slice::from_ref(&parent), &[receipt], true)?, 1);
    assert_eq!(classify(&store, &parent)?, None);
    assert_eq!(store.outgoing()?[0].parent_op_id.as_ref(), Some(&parent.op_id));
    for first in [4, 6] {
        let before = store.outgoing()?;
        let boundary = store.outgoing_boundary()?;
        if first == 4 {
            assert!(store.begin_sync_epoch_requeued("v2")?);
        } else {
            assert!(store.begin_sync_epoch_requeued("changed").is_err());
            store.reset_sync_snapshot()?;
        }
        assert!(store.outgoing_through(boundary)?.is_empty());
        let after = store.outgoing()?;
        assert_eq!((before.len(), after.len()), (2, 2));
        for (old, new) in before.iter().zip(&after) {
            assert_eq!(classify(&store, old)?, None);
            assert_ne!(old.op_id, new.op_id);
            assert_eq!(serde_json::to_vec(&old.blob)?, serde_json::to_vec(&new.blob)?);
        }
        assert_eq!(after[0].parent_op_id, None);
        assert_eq!(after[1].parent_op_id.as_ref(), Some(&after[0].op_id));
        drop(store);
        store = LocalStore::open(&path)?;
        assert!(!store.begin_sync_epoch_requeued("v2")?);
        assert_eq!(serde_json::to_vec(&store.outgoing()?)?, serde_json::to_vec(&after)?);
        assert_eq!(classify(&store, &after[0])?, Some((first, false)));
        assert_eq!(classify(&store, &after[1])?, Some((first + 1, true)));
    }
    Ok(())
}

#[test]
fn independent_head_does_not_mask_an_invalid_or_missing_memory() -> Result<()> {
    let (_dir, store, scope) = fixture()?;
    store.install_store_scope(&scope, Some("https://fixture.invalid"))?;
    let keys = SessionKeys::from_urk([19; 32])?;
    let mut first = record("one")?;
    first.payload.unknown_fields = Default::default();
    store.put_record(&first)?;
    store.commit_outbox_seal(store.prepare_outbox_seal(&keys, 1)?.unwrap())?;
    let op = store.outgoing()?.remove(0);
    store.put_record(&record("other")?)?;
    assert_eq!(classify(&store, &op)?, Some((1, true)));
    for sql in [
        "UPDATE memories SET dirty=2 WHERE id='one'",
        "UPDATE memories SET dirty=x'ff' WHERE id='one'",
        "DELETE FROM memories WHERE id='one'",
    ] {
        let tx = store.connection.unchecked_transaction()?;
        tx.execute(sql, [])?;
        assert!(classify(&store, &op).is_err(), "{sql}");
        tx.rollback()?;
    }
    assert_eq!(classify(&store, &op)?, Some((1, true)));
    Ok(())
}

#[test]
fn receipt_lookup_uses_operation_object_and_head_indexes() -> Result<()> {
    let (_dir, store, _scope) = fixture()?;
    let mut query = store.connection.prepare(&format!("EXPLAIN QUERY PLAN {RECEIPT_LOOKUP}"))?;
    let plan = query.query_map(["op", "x"], |row| row.get::<_, String>(3))?
        .collect::<rusqlite::Result<Vec<_>>>()?.join("\n");
    for detail in ["SEARCH o", "(op_id=?)", "SEARCH m", "SEARCH h USING COVERING INDEX sync_outbox_object (id=?)"] {
        assert!(plan.contains(detail), "{plan}");
    }
    assert!(!plan.contains("SCAN") && !plan.contains("TEMP B-TREE"), "{plan}");
    Ok(())
}
