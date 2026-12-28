#![cfg(test)]

use super::*;

#[test]
fn reset_releases_decisions_bound_to_replaced_operations() -> Result<()> {
    for action in ["restore", "merge", "take_incoming"] {
        let (dir, store, keys) = build_fixture(true)?;
        store.maintain_sync_storage()?;
        if action == "restore" {
            store.restore_sync_version(&keys, None, Some(2), Some("epoch"))?;
        } else {
            let content = (action == "merge").then_some("merged");
            store.queue_conflict_resolution(&keys, "epoch", 2, 3, action, content)?;
        }
        let seal = store
            .prepare_outbox_seal(&keys, store.outgoing_boundary()?)?
            .unwrap();
        store.commit_outbox_seal(seal)?;
        let original = store.outgoing()?;
        assert_eq!(original.len(), 1);
        store.reset_sync_snapshot(&keys)?;
        drop(store);

        let store = LocalStore::open_existing(&dir.path().join("local.db"))?;
        store.begin_sync_epoch("epoch")?;
        let replacement = store.outgoing()?;
        assert_eq!(replacement.len(), 1);
        assert_ne!(replacement[0].op_id, original[0].op_id);
        let acknowledge = |ops: &[Operation]| {
            let receipt = Receipt {
                op_id: ops[0].op_id.clone(),
                status: "applied".into(),
                stored_rev: 4,
                head_rev: 4,
            };
            store.acknowledge(ops, &[receipt], false)
        };
        assert_eq!(acknowledge(&original)?, 0);
        assert_eq!(acknowledge(&replacement)?, 1);
        store.maintain_sync_storage()?;
        assert_eq!(store.processed_conflict_action("epoch", 2)?, None);
        assert!(store.outgoing_resolutions()?.is_empty());
        assert_eq!(store.resolution_boundary()?, 0, "{action}");
        let retained = store
            .connection
            .prepare("SELECT 1 FROM sync_outbox WHERE op_id=?1")?
            .exists([&original[0].op_id])?;
        assert_eq!(retained, action == "take_incoming");
        store.restore_sync_version(&keys, None, Some(2), Some("epoch"))?;
        assert_eq!(store.sync_counts()?.0, 1);
    }
    Ok(())
}

#[test]
fn resolution_retry_keeps_the_reviewed_choice_and_one_effect() -> Result<()> {
    for action in ["keep_current", "take_incoming"] {
        check_resolution_retry(action, true)?;
    }
    Ok(())
}

#[test]
fn merge_retains_base_after_early_cleanup() -> Result<()> {
    check_resolution_retry("merge", true)
}

#[test]
fn merge_retains_base_during_late_cleanup() -> Result<()> {
    check_resolution_retry("merge", false)
}

#[test]
fn restore_retains_base_after_early_cleanup() -> Result<()> {
    check_resolution_retry("restore", true)
}

#[test]
fn restore_retains_base_during_late_cleanup() -> Result<()> {
    check_resolution_retry("restore", false)
}

fn check_resolution_retry(action: &str, prune_before_review: bool) -> Result<()> {
    let (dir, store, keys) = build_fixture(true)?;
    // A previous sync can reclaim the inbox copy before the user reviews the head.
    if prune_before_review {
        store.maintain_sync_storage()?;
    }
    let reviewed: String = store.connection.query_row(
        "SELECT wire FROM sync_remote_heads WHERE id='entry' AND rev=3",
        [],
        |r| r.get(0),
    )?;
    let content = (action == "merge").then_some("combined");
    if action == "restore" {
        store.restore_sync_version(&keys, None, Some(2), Some("epoch"))?;
    } else {
        store.queue_conflict_resolution(&keys, "epoch", 2, 3, action, content)?;
    }
    let expected = match action {
        "keep_current" => "current",
        "merge" => "combined",
        _ => "unique old edit",
    };
    assert_eq!(
        store.read_record("entry")?.unwrap().payload.content,
        expected
    );
    let mut head = 3;
    if action != "keep_current" {
        assert!(store.outgoing_resolutions()?.is_empty());
        assert!(store
            .queue_conflict_resolution(&keys, "epoch", 2, 3, "keep_current", None)
            .is_err());
        let seal = store
            .prepare_outbox_seal(&keys, store.outgoing_boundary()?)?
            .unwrap();
        store.commit_outbox_seal(seal)?;
        let ops = store.outgoing()?;
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].base_rev, Some(3));
        assert_eq!(MemoryEngine::open(&keys, &ops[0].blob)?.content, expected);
        head = 4;
        store.acknowledge(
            &ops,
            &[Receipt {
                op_id: ops[0].op_id.clone(),
                status: "applied".into(),
                stored_rev: head,
                head_rev: head,
            }],
            false,
        )?;
        store.apply_page(
            &keys,
            &Page {
                epoch: "epoch".into(),
                until: head,
                cursor: head,
                has_more: false,
                total: 1,
                alive: 1,
                changes: vec![Change {
                    rev: head,
                    op_id: Some(ops[0].op_id.clone()),
                    status: "applied".into(),
                    blob: ops[0].blob.clone(),
                }],
            },
            false,
        )?;
    }
    let sent = store.outgoing_resolutions()?;
    assert_eq!(sent.len(), 1);
    let reply = ResolveReply {
        results: vec![ResolutionResult {
            conflict_rev: 2,
            outcome: "processed".into(),
            resolution: Some(Resolution {
                seq: 1,
                conflict_rev: 2,
                id: "entry".into(),
                action: action.into(),
                head_rev: head,
                restore_op_id: sent[0].restore_op_id.clone(),
                processed_at: "now".into(),
            }),
        }],
    };
    // Lose the reply after the server has processed the original decision.
    drop(store);
    let store = LocalStore::open_existing(&dir.path().join("local.db"))?;
    store.maintain_sync_storage()?;
    if action == "take_incoming" {
        store.queue_conflict_resolution(&keys, "epoch", 2, 3, action, None)?;
    }
    let retry = store.outgoing_resolutions()?;
    assert_eq!(serde_json::to_value(&sent)?, serde_json::to_value(&retry)?);
    let reviewed_wire = || {
        store
            .connection
            .query_row(
                "SELECT wire FROM sync_inbox WHERE epoch='epoch' AND rev=3",
                [],
                |r| r.get::<_, String>(0),
            )
            .optional()
    };
    if action != "keep_current" {
        assert_eq!(sent[0].expected_head_rev, 0);
        assert_eq!(reviewed_wire()?.as_ref(), Some(&reviewed));
    }
    assert!(store
        .acknowledge_resolutions("old", &retry, &reply)
        .is_err());
    let mut wrong = reply.clone();
    wrong.results[0].resolution.as_mut().unwrap().id = "another".into();
    assert!(store
        .acknowledge_resolutions("epoch", &retry, &wrong)
        .is_err());
    assert_eq!(store.outgoing_resolutions()?.len(), 1);
    store.acknowledge_resolutions("epoch", &retry, &reply)?;
    store.acknowledge_resolutions("epoch", &sent, &reply)?;
    assert!(store.outgoing_resolutions()?.is_empty());
    assert_eq!(
        store.processed_conflict_action("epoch", 2)?.as_deref(),
        Some(action)
    );
    assert_eq!(
        store.read_record("entry")?.unwrap().payload.content,
        expected
    );
    assert_eq!(
        store
            .connection
            .query_row("SELECT rev FROM sync_base", [], |r| r.get::<_, i64>(0))?,
        head
    );
    assert_eq!(
        store
            .connection
            .query_row("SELECT count(*) FROM sync_outbox", [], |r| r
                .get::<_, i64>(0))?,
        i64::from(head == 4)
    );
    store.maintain_sync_storage()?;
    assert_eq!(reviewed_wire()?, None);
    Ok(())
}

#[test]
fn history_preserves_pending_and_undecodable_evidence() -> Result<()> {
    let (dir, store, keys) = build_fixture(true)?;
    let wrong = SessionKeys::from_urk([8; 32])?;
    let page = Page {
        epoch: "old".into(),
        cursor: 8,
        until: 8,
        has_more: false,
        total: 1,
        alive: 1,
        changes: vec![Change {
            rev: 8,
            status: "applied".into(),
            op_id: Some("old-id".into()),
            blob: sealed(&keys, "retained", "2026-01-01T00:00:00Z")?,
        }],
    };
    store.cache_history(&page)?;
    let mut replacement = page.clone();
    replacement.changes[0].blob.ciphertext.push('0');
    assert!(store.cache_history(&replacement).is_err());
    assert!(store
        .restore_sync_version(&wrong, None, Some(8), Some("old"))
        .is_err());
    store.maintain_sync_storage()?;
    drop(store);
    let store = LocalStore::open_existing(&dir.path().join("local.db"))?;
    assert_eq!(
        store.restore_sync_version(&keys, Some("old-id"), None, None)?,
        "entry"
    );
    assert_eq!(
        store.read_record("entry")?.unwrap().payload.content,
        "retained"
    );
    assert!(store
        .restore_sync_version(&keys, None, Some(2), Some("epoch"))
        .is_err());
    let seal = store
        .prepare_outbox_seal(&keys, store.outgoing_boundary()?)?
        .unwrap();
    store.commit_outbox_seal(seal)?;
    assert!(store
        .restore_sync_version(&keys, None, Some(2), Some("epoch"))
        .is_err());
    let ops = store.outgoing()?;
    assert_eq!(ops.len(), 1);
    assert_eq!(MemoryEngine::open(&keys, &ops[0].blob)?.content, "retained");
    Ok(())
}

#[test]
fn historical_rewrite_retains_complete_original_before_applying() -> Result<()> {
    for field in ["kind", "links", "metadata", "extensions"] {
        for v2 in [false, true] {
            let (_dir, store, keys) = build_fixture(true)?;
            if !v2 {
                store.reset_sync_snapshot(&keys)?;
            }
            let mut rich = store.read_record("entry")?.unwrap();
            match field {
                "kind" => rich.payload.kind = " Context ".into(),
                "links" => rich.payload.see_also = vec!["b".into(), "a".into(), "b".into()],
                "metadata" => {
                    store.meta_set("memory_metadata_v1_enabled", "1")?;
                    rich.payload.metadata.memory_contract = 1;
                    rich.payload.metadata.artifact = Some(serde_json::from_value(
                        serde_json::json!({"path":"fixture"}),
                    )?);
                }
                _ => {
                    rich.payload
                        .unknown_fields
                        .insert("future".into(), serde_json::json!({"nested":[null,2]}));
                }
            }
            crate::transport::local::structured_record::write(&store.connection, &rich, Some(false))?;
            let old = sealed(&keys, "old writer", "2026-12-12T00:00:00Z")?;
            let expected = MemoryEngine::open_record(&keys, &old)?;
            let result = if v2 {
                store.apply_page(
                    &keys,
                    &Page {
                        epoch: "epoch".into(),
                        cursor: 4,
                        until: 4,
                        has_more: false,
                        total: 1,
                        alive: 1,
                        changes: vec![Change {
                            rev: 4,
                            status: "applied".into(),
                            op_id: None,
                            blob: old,
                        }],
                    },
                    false,
                )
            } else {
                store.apply_legacy(&keys, vec![old], 4)
            };
            assert_eq!(result?, 1);
            assert_eq!(
                serde_json::to_value(store.read_record("entry")?.unwrap().payload)?,
                serde_json::to_value(expected.payload)?
            );
            let originals: Vec<_> = store.sync_history(Some("entry"))?.into_iter()
                .filter(|value| value["epoch"].as_str().is_some_and(|epoch| epoch.starts_with("local:compatibility:")))
                .collect();
            assert_eq!(originals.len(), 1);
            let saved: StoredMemory = serde_json::from_value(originals[0]["blob"].clone())?;
            let payload: serde_json::Value = serde_json::from_str(&keys.decrypt_content(&saved.ciphertext, &saved.nonce)?)?;
            assert_eq!(payload, serde_json::to_value(rich.payload)?);
            assert_eq!(
                store.meta_get("sync_v2_cursor")?.as_deref(),
                v2.then_some("4")
            );
            assert_eq!(store.meta_get("sync_cursor")?.as_deref(), (!v2).then_some("4"));
        }
    }
    Ok(())
}

#[test]
fn reviewed_tombstones_use_the_inspected_base_and_keep_their_intent() -> Result<()> {
    for empty in [false, true] {
        let (_dir, store, keys) = build_fixture(true)?;
        let mut candidate = sealed(&keys, "deleted body", "2026-12-01T00:00:00Z")?;
        candidate.deleted = true;
        if empty {
            candidate.ciphertext.clear();
            candidate.nonce.clear();
        }
        let page = Page {
            epoch: "epoch".into(),
            cursor: 4,
            until: 4,
            has_more: false,
            total: 1,
            alive: 1,
            changes: vec![Change {
                rev: 4,
                status: "conflict_saved".into(),
                op_id: Some("remote-delete".into()),
                blob: candidate,
            }],
        };
        store.apply_page(&keys, &page, false)?;
        store.queue_conflict_resolution(&keys, "epoch", 4, 3, "take_incoming", None)?;
        store.queue_conflict_resolution(&keys, "epoch", 4, 3, "take_incoming", None)?;
        if !empty {
            let seal = store
                .prepare_outbox_seal(&keys, store.outgoing_boundary()?)?
                .unwrap();
            store.commit_outbox_seal(seal)?;
        }
        let ops = store.outgoing()?;
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].base_rev, Some(3));
        assert!(ops[0].blob.deleted);
        assert_eq!(ops[0].blob.ciphertext.is_empty(), empty);
        assert_eq!(store.read_record("entry")?.is_none(), empty);
        assert!(store.outgoing_resolutions()?.is_empty());
    }
    Ok(())
}
