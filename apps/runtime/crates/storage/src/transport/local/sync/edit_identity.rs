#![cfg(test)]
//! Exercise real receipts against captured edits; no separate classifier.
use super::*;
use crate::transport::local::store_scope::tests::{fixture, record};
fn receipt(op: &Operation) -> Receipt {
    Receipt { op_id: op.op_id.clone(), status: "applied".into(), stored_rev: 1, head_rev: 1 }
}
fn dirty(store: &LocalStore) -> Result<bool> {
    Ok(store.connection.query_row("SELECT dirty FROM memories WHERE id='entry'",[],|r|r.get(0))?)
}
#[test]
fn real_receipt_clears_only_current_capture_across_restart() -> Result<()> {
    for legacy in [false,true] {
        for keys in [SessionKeys::from_urk([19;32])?,SessionKeys::from_legacy_urk([17;32])?] {
            let (_dir,store,scope)=fixture()?;
            store.install_store_scope(&scope,Some("https://fixture.invalid"))?;
            let mut edit=record("entry")?;
            edit.payload.unknown_fields=Default::default();
            store.put_record(&edit)?;
            store.commit_outbox_seal(store.prepare_outbox_seal(&keys,1)?.unwrap())?;
            let sent=store.outgoing()?;
            edit.payload.content="successor".into();
            store.put_record(&edit)?;
            assert_eq!(store.acknowledge(&sent,&[receipt(&sent[0])],legacy)?,1);
            assert!(dirty(&store)?,"late receipt cleared unsealed successor");
            drop(store);
            let store=LocalStore::open_existing(&scope.database)?;
            assert!(dirty(&store)?);
            store.commit_outbox_seal(store.prepare_outbox_seal(&keys,2)?.unwrap())?;
            let next=store.outgoing()?;
            assert_eq!(next.len(),1);
            let plain=keys.decrypt_content(&next[0].blob.ciphertext,&next[0].blob.nonce)?;
            assert_eq!(serde_json::from_str::<serde_json::Value>(&plain)?["content"],"successor");
            assert_eq!(store.acknowledge(&next,&[receipt(&next[0])],legacy)?,1);
            assert!(!dirty(&store)?,"current sealed receipt left head dirty");
            assert_eq!(store.acknowledge(&sent,&[receipt(&sent[0])],legacy)?,0);
        }
    }
    Ok(())
}
#[test]
fn real_receipt_does_not_clear_later_equal_time_a_b_a_capture() -> Result<()> {
    for legacy in [false,true] {
        let dir=tempfile::tempdir()?;
        let store=LocalStore::open(&dir.path().join("queue.db"))?;
        let mut edit=StoredMemory::new_pending("entry".into(),"owner".into());
        edit.updated_at="2026-09-19T00:00:00.001Z".into(); edit.nonce="fixture".into(); edit.ciphertext="A".into();
        store.put_inner_policy(&edit,true,true)?;
        let sent=store.outgoing()?;
        for body in ["B","A"] { edit.ciphertext=body.into(); store.put_inner_policy(&edit,true,true)?; }
        store.acknowledge(&sent,&[receipt(&sent[0])],legacy)?;
        assert!(dirty(&store)?,"first A receipt cleared later A");
        let next=store.outgoing()?;
        let receipts:Vec<_>=next.iter().map(receipt).collect();
        assert_eq!(store.acknowledge(&next,&receipts,legacy)?,2);
        assert!(!dirty(&store)?);
    }
    Ok(())
}

#[test]
fn invalid_receipt_rolls_back_the_whole_batch() -> Result<()> {
    let dir=tempfile::tempdir()?;
    let store=LocalStore::open(&dir.path().join("queue.db"))?;
    for id in ["entry","other"] {
        let mut edit=StoredMemory::new_pending(id.into(),"owner".into());
        edit.updated_at="2026-09-19T00:00:00.001Z".into(); edit.deleted=true;
        store.put_inner_policy(&edit,true,true)?;
    }
    let sent=store.outgoing()?;
    let before=serde_json::to_vec(&sent)?;
    let receipts:Vec<_>=sent.iter().map(receipt).collect();
    for field in ["id","ciphertext","parent"] {
        let mut wrong=sent.clone();
        match field {
            "id" => wrong[1].blob.id="entry".into(),
            "ciphertext" => wrong[1].blob.ciphertext="different".into(),
            _ => wrong[1].parent_op_id=Some("different".into()),
        }
        assert!(store.acknowledge(&wrong,&receipts,false).is_err(),"{field}");
        assert_eq!(serde_json::to_vec(&store.outgoing()?)?,before);
        assert!(dirty(&store)?);
    }
    Ok(())
}

#[test]
fn receipt_refuses_unknown_working_head_without_retiring_pending_evidence() -> Result<()> {
    for damage in ["UPDATE memories SET dirty=2 WHERE id='entry'",
        "UPDATE memories SET dirty=x'ff' WHERE id='entry'", "DELETE FROM memories WHERE id='entry'"] {
        let dir=tempfile::tempdir()?;
        let store=LocalStore::open(&dir.path().join("queue.db"))?;
        let mut edit=StoredMemory::new_pending("entry".into(),"owner".into());
        edit.updated_at="2026-09-19T00:00:00.001Z".into(); edit.deleted=true;
        store.put_inner_policy(&edit,true,true)?;
        let sent=store.outgoing()?;
        store.connection.execute(damage,[])?;
        assert!(store.acknowledge(&sent,&[receipt(&sent[0])],false).is_err(),"{damage}");
        assert_eq!(serde_json::to_vec(&store.outgoing()?)?,serde_json::to_vec(&sent)?);
    }
    Ok(())
}

#[test]
fn late_receipts_cannot_acquire_reissued_identity_after_negotiation_or_reset() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("queue.db");
    let store = LocalStore::open(&path)?;
    for millis in [1, 2, 3] {
        let mut edit = StoredMemory::new_pending("entry".into(), "owner".into());
        edit.updated_at = format!("2026-09-19T00:00:00.{millis:03}Z");
        edit.deleted = true;
        store.put_inner_policy(&edit, true, true)?;
    }
    let first = store.outgoing()?.remove(0);
    store.acknowledge(std::slice::from_ref(&first), &[receipt(&first)], true)?;
    let before_negotiation = store.outgoing()?;
    assert!(store.begin_sync_epoch_requeued("epoch")?);
    let after_negotiation = store.outgoing()?;
    assert_eq!(after_negotiation.len(), 2);
    let receipts: Vec<_> = before_negotiation.iter().map(receipt).collect();
    assert_eq!(store.acknowledge(&before_negotiation, &receipts, false)?, 0);
    assert!(dirty(&store)?);
    assert_eq!(serde_json::to_vec(&store.outgoing()?)?, serde_json::to_vec(&after_negotiation)?);
    store.reset_sync_snapshot()?;
    let after_reset = store.outgoing()?;
    assert_eq!(after_reset.len(), 2);
    // Reclamation may remove the old identities entirely; late receipts remain harmless.
    store.maintain_sync_storage()?;
    drop(store);
    let store = LocalStore::open(&path)?;
    let receipts: Vec<_> = after_negotiation.iter().map(receipt).collect();
    assert_eq!(store.acknowledge(&after_negotiation, &receipts, false)?, 0);
    assert!(dirty(&store)?);
    assert_eq!(serde_json::to_vec(&store.outgoing()?)?, serde_json::to_vec(&after_reset)?);
    assert!(after_reset.iter().all(|op| op.blob.deleted && op.blob.ciphertext.is_empty()));
    let receipts: Vec<_> = after_reset.iter().map(receipt).collect();
    assert_eq!(store.acknowledge(&after_reset, &receipts, false)?, 2);
    assert!(!dirty(&store)?);
    Ok(())
}
