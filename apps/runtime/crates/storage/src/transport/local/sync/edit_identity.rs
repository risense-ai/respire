//! Preview #376. Read-only receipt classification within a verified store.
use super::*;

fn classify(store: &LocalStore, op: &Operation) -> Result<Option<(i64, bool)>> {
    let pending = store
        .connection
        .query_row(RECEIPT_LOOKUP, params![op.op_id, op.blob.id], |row| {
            Ok((row.get::<_, bool>(1)?, row.get(0)?, row.get(2)?))
        })
        .optional()?;
    Ok(pending.and_then(|(matches, seq, current)| matches.then_some((seq, current))))
}

fn edit(store: &LocalStore, id: &str, value: &str, bound: bool) -> Result<()> {
    let mut row = StoredMemory::new_pending(id.into(), "u".into());
    row.updated_at = "2026-09-19T00:00:00.001Z".into();
    row.ciphertext = value.into();
    row.deleted = value.is_empty();
    // Supply eligibility and bypass the legacy dirty timestamp tie guard.
    assert!(store.put_inner_policy(&row, bound, true)?);
    Ok(())
}

fn confirm(store: &LocalStore, op: &Operation, legacy: bool) -> Result<()> {
    let receipt = Receipt {
        op_id: op.op_id.clone(),
        status: "applied".into(),
        stored_rev: 1,
        head_rev: 1,
    };
    assert_eq!(
        store.acknowledge(std::slice::from_ref(op), &[receipt], legacy)?,
        1
    );
    Ok(())
}

#[test]
fn equal_time_aba_and_recreation_keep_the_last_capture() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("scope.db");
    let store = LocalStore::open(&path)?;
    edit(&store, "x", "A", true)?;
    edit(&store, "x", "B", true)?;
    let ab = store.outgoing()?;
    assert_eq!(classify(&store, &ab[0])?, Some((1, false)));
    assert_eq!(classify(&store, &ab[1])?, Some((2, true)));
    edit(&store, "x", "A", true)?;
    let aba = store.outgoing()?;
    assert_eq!(aba.len(), 3);
    assert_eq!(
        serde_json::to_vec(&aba[0].blob)?,
        serde_json::to_vec(&aba[2].blob)?
    );
    assert_ne!(aba[0].op_id, aba[2].op_id);
    assert_eq!(classify(&store, &aba[0])?, Some((1, false)));
    assert_eq!(classify(&store, &aba[2])?, Some((3, true)));
    edit(&store, "x", "", true)?;
    let tomb = store.outgoing()?.remove(3);
    assert!(tomb.blob.deleted);
    assert_eq!(classify(&store, &tomb)?, Some((4, true)));
    edit(&store, "x", "A", true)?;
    let mut recreated = store.outgoing()?.remove(4);
    assert!(!recreated.blob.deleted);
    let token = store.memory_revision()?;
    edit(&store, "other", "A", true)?;
    assert_ne!(store.memory_revision()?, token);
    store.meta_set("sync_v2_cursor", "900")?;
    store
        .connection
        .execute("INSERT INTO sync_base VALUES ('x',42)", [])?;
    drop(store);
    let store = LocalStore::open(&path)?;
    assert_eq!(classify(&store, &tomb)?, Some((4, false)));
    assert_eq!(classify(&store, &aba[2])?, Some((3, false)));
    assert_eq!(classify(&store, &recreated)?, Some((5, true)));
    let other = LocalStore::open(&dir.path().join("other.db"))?;
    edit(&other, "x", "A", true)?;
    assert_eq!(classify(&other, &recreated)?, None);
    recreated.blob.id = "other".into();
    assert_eq!(classify(&store, &recreated)?, None);
    Ok(())
}

#[test]
fn reverse_receipts_never_promote_pending_ancestors() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("reverse.db");
    let store = LocalStore::open(&path)?;
    edit(&store, "x", "A", true)?;
    edit(&store, "x", "B", true)?;
    let sent = store.outgoing()?;
    let token = store.memory_revision()?;
    confirm(&store, &sent[1], false)?;
    assert_eq!(classify(&store, &sent[1])?, None);
    assert_eq!(classify(&store, &sent[0])?, Some((1, false)));
    assert_eq!(store.prune_sync_history()?, 1);
    drop(store);
    let store = LocalStore::open(&path)?;
    assert_eq!(classify(&store, &sent[0])?, Some((1, false)));
    confirm(&store, &sent[0], false)?;
    assert_eq!(classify(&store, &sent[0])?, None);
    assert!(store.outgoing()?.is_empty());
    assert!(store.all_dirty()?.is_empty());
    assert_eq!(store.memory_revision()?, token);
    let winner: String =
        store
            .connection
            .query_row("SELECT ciphertext FROM memories WHERE id='x'", [], |r| {
                r.get(0)
            })?;
    assert_eq!(winner, "B");
    Ok(())
}

#[test]
fn unbound_edits_have_no_pending_identity_on_reopen() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("unbound.db");
    let store = LocalStore::open(&path)?;
    for value in ["A", "B", "", "C"] {
        edit(&store, "x", value, false)?;
        assert_eq!(store.outgoing_boundary()?, 0);
    }
    drop(store);
    let store = LocalStore::open(&path)?;
    let row: (String, bool, i64) = store.connection.query_row(
        "SELECT ciphertext, dirty, (SELECT count(*) FROM sync_outbox) FROM memories WHERE id='x'",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    assert_eq!(row, ("C".into(), false, 0));
    Ok(())
}

#[test]
fn only_legacy_parent_negotiation_and_reset_replace_identity() -> Result<()> {
    let keys = SessionKeys::from_urk([9; 32])?;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("epoch.db");
    let store = LocalStore::open(&path)?;
    store
        .connection
        .execute("INSERT INTO sync_base VALUES ('x',42)", [])?;
    edit(&store, "x", "parent", true)?;
    edit(&store, "x", "child", true)?;
    edit(&store, "y", "other", true)?;
    edit(&store, "x", "head", true)?;
    let parent = store.outgoing()?.remove(0);
    confirm(&store, &parent, true)?;
    let original = store.outgoing()?;
    assert_eq!(original[0].parent_op_id.as_ref(), Some(&parent.op_id));
    assert_eq!(original[0].base_rev, Some(42));
    drop(store);
    let mut store = LocalStore::open(&path)?;
    assert_eq!(
        serde_json::to_vec(&store.outgoing()?)?,
        serde_json::to_vec(&original)?
    );
    for first in [5, 8] {
        let before = store.outgoing()?;
        let boundary = store.outgoing_boundary()?;
        if first == 5 {
            assert!(store.begin_sync_epoch_requeued("v2")?);
        } else {
            assert!(store.begin_sync_epoch_requeued("changed").is_err());
            assert_eq!(
                serde_json::to_vec(&store.outgoing()?)?,
                serde_json::to_vec(&before)?
            );
            store.reset_sync_snapshot(&keys)?;
        }
        assert!(store.outgoing_through(boundary)?.is_empty());
        let after = store.outgoing()?;
        assert_eq!(after.len(), 3);
        for (old, new) in before.iter().zip(&after) {
            assert_ne!(old.op_id, new.op_id);
            assert_eq!(classify(&store, old)?, None);
            let archived: bool = store.connection.query_row(
                "SELECT state LIKE 'rebased:%' AND parent_op_id IS ?2 AND base_rev IS ?3
                 FROM sync_outbox WHERE op_id=?1",
                params![old.op_id, old.parent_op_id, old.base_rev],
                |r| r.get(0),
            )?;
            assert!(archived);
            assert_eq!(
                serde_json::to_vec(&old.blob)?,
                serde_json::to_vec(&new.blob)?
            );
            assert_eq!(new.base_rev, None);
        }
        assert_eq!(after[0].parent_op_id, None);
        assert_eq!(after[1].parent_op_id, None);
        assert_eq!(after[2].parent_op_id.as_ref(), Some(&after[0].op_id));
        drop(store);
        store = LocalStore::open(&path)?;
        assert!(!store.begin_sync_epoch_requeued("v2")?);
        assert_eq!(
            serde_json::to_vec(&store.outgoing()?)?,
            serde_json::to_vec(&after)?
        );
        assert_eq!(classify(&store, &after[0])?, Some((first, false)));
        assert_eq!(classify(&store, &after[1])?, Some((first + 1, true)));
        assert_eq!(classify(&store, &after[2])?, Some((first + 2, true)));
    }
    Ok(())
}

#[test]
fn receipt_uses_operation_object_and_head_indexes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = LocalStore::open(&dir.path().join("plan.db"))?;
    let mut stmt = store
        .connection
        .prepare(&format!("EXPLAIN QUERY PLAN {RECEIPT_LOOKUP}"))?;
    let plan = stmt
        .query_map(["op", "x"], |r| r.get::<_, String>(3))?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .join("\n");
    println!("{plan}");
    for detail in [
        "SEARCH o",
        "(op_id=?)",
        "SEARCH m",
        "SEARCH h USING COVERING INDEX sync_outbox_object (id=?)",
    ] {
        assert!(plan.contains(detail), "{plan}");
    }
    assert!(
        !plan.contains("SCAN") && !plan.contains("TEMP B-TREE"),
        "{plan}"
    );
    Ok(())
}

#[test]
fn interrupted_receipt_preserves_the_submitted_identity() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("interrupted.db");
    let store = LocalStore::open(&path)?;
    edit(&store, "x", "A", true)?;
    assert!(!store.begin_sync_epoch_requeued("v2")?);
    let sent = store.outgoing()?;
    store.connection.execute_batch(
        "CREATE TEMP TRIGGER interrupt_receipt AFTER UPDATE OF state ON sync_outbox
         BEGIN SELECT RAISE(ABORT, 'receipt interrupted'); END;",
    )?;
    let error = confirm(&store, &sent[0], false).unwrap_err();
    assert!(error.to_string().contains("receipt interrupted"));
    drop(store);
    let store = LocalStore::open(&path)?;
    assert!(!store.begin_sync_epoch_requeued("v2")?);
    assert_eq!(
        serde_json::to_vec(&store.outgoing()?)?,
        serde_json::to_vec(&sent)?
    );
    assert_eq!(classify(&store, &sent[0])?, Some((1, true)));
    confirm(&store, &sent[0], false)?;
    assert_eq!(classify(&store, &sent[0])?, None);
    assert!(store.all_dirty()?.is_empty());
    Ok(())
}

mod receipts;
