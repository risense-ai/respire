#![cfg(test)]

//! Synthetic old-shaped rewrites, never a historical-binary qualification.
#![cfg(test)]
use super::*;

fn copy(record: &LocalRecord) -> LocalRecord {
    LocalRecord {
        id: record.id.clone(),
        user: record.user.clone(),
        deleted: record.deleted,
        updated_at: record.updated_at.clone(),
        payload: record.payload.clone(),
    }
}

fn value(record: &LocalRecord) -> serde_json::Value {
    json!({"id":record.id, "user":record.user, "deleted":record.deleted,
        "updated_at":record.updated_at, "payload":record.payload})
}

fn saved_value(keys: &SessionKeys, blob: &StoredMemory) -> Result<serde_json::Value> {
    Ok(
        json!({"id":blob.id, "user":blob.user, "deleted":blob.deleted,
        "updated_at":blob.updated_at,
        "payload":serde_json::from_str::<serde_json::Value>(&keys.decrypt_content(&blob.ciphertext, &blob.nonce)?)?}),
    )
}

fn apply(store: &LocalStore, keys: &SessionKeys, next: LocalRecord, v2: bool) -> Result<()> {
    let blob = wire(keys, &next)?;
    deliver(store, keys, blob, v2)
}

fn deliver(store: &LocalStore, keys: &SessionKeys, blob: StoredMemory, v2: bool) -> Result<()> {
    if v2 {
        store.apply_page(keys, &page(2, blob), false)?;
    } else {
        store.apply_legacy(keys, vec![blob], 2)?;
    }
    Ok(())
}

fn wire(keys: &SessionKeys, record: &LocalRecord) -> Result<StoredMemory> {
    let mut blob = StoredMemory::new_pending(record.id.clone(), record.user.clone());
    blob.updated_at = record.updated_at.clone();
    blob.deleted = record.deleted;
    (blob.nonce, blob.ciphertext) =
        keys.encrypt_content(&serde_json::to_string(&record.payload)?)?;
    Ok(blob)
}

fn seed(store: &LocalStore, original: &LocalRecord) -> Result<()> {
    store.meta_set("memory_metadata_v1_enabled", "1")?;
    super::super::super::super::structured_record::write(&store.connection, original, Some(false))
}

fn snapshots(store: &LocalStore) -> Result<Vec<serde_json::Value>> {
    Ok(store
        .sync_history(Some("entry"))?
        .into_iter()
        .filter(|v| {
            v["epoch"]
                .as_str()
                .is_some_and(|s| s.starts_with("local:compatibility:"))
        })
        .collect())
}

#[test]
fn old_shaped_tag_normalization_keeps_complete_original() -> Result<()> {
    for v2 in [true, false] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("preview.db");
        let store = fixture(&path)?;
        if !v2 {
            store
                .connection
                .execute("DELETE FROM meta WHERE key='sync_v2_epoch'", [])?;
        }
        let keys = SessionKeys::from_urk([4; 32])?;
        let mut original = record(&format!("{}TAIL", "unicode-\u{03bb}".repeat(100)))?;
        original.payload.tags = " a, b ,,a ".into();
        seed(&store, &original)?;
        let mut next = copy(&original);
        next.updated_at = "2026-10-02T00:00:00Z".into();
        next.payload.tags = "a,b,a".into();
        next.payload.title = "old title edit".into();
        next.payload.parent_id = "other-parent".into();
        let inbound = wire(&keys, &next)?;
        deliver(&store, &keys, inbound.clone(), v2)?;
        assert_eq!(value(&store.read_record("entry")?.unwrap()), value(&next));
        let saved = snapshots(&store)?;
        assert_eq!(
            saved.len(),
            1,
            "tag normalization silently lost raw tags (V2={v2})"
        );
        let blob: StoredMemory = serde_json::from_value(saved[0]["blob"].clone())?;
        assert_eq!(saved_value(&keys, &blob)?, value(&original));
        assert!(store.outgoing()?.is_empty());
        store.maintain_sync_storage()?;
        drop(store);
        let store = LocalStore::open_existing(&path)?;
        assert_eq!(snapshots(&store)?.len(), 1);
        let conflicts = store.list_conflicts(Some(&keys), Some("entry"), false)?;
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0]["reason"], "incoming_compatibility_field_loss");
        assert_eq!(store.list_conflict_metadata(Some("entry"), false)?.len(), 1);
        assert_eq!(store.sync_counts()?, (0, 1, 0));
        // V1 duplicate fetch and V2 exact-page replay must not create history.
        deliver(&store, &keys, inbound, v2)?;
        store.materialize_received(&keys)?;
        assert_eq!(snapshots(&store)?.len(), 1);
        let epoch = saved[0]["epoch"].as_str().unwrap();
        store.restore_sync_version(&keys, None, Some(1), Some(epoch))?;
        let restored = store.read_record("entry")?.unwrap();
        assert_eq!(restored.payload.tags, original.payload.tags);
        assert_eq!(restored.payload.content, original.payload.content);
        assert_eq!(restored.payload.title, original.payload.title);
        assert_eq!(restored.payload.parent_id, original.payload.parent_id);
        let seal = store
            .prepare_outbox_seal(&keys, store.outgoing_boundary()?)?
            .unwrap();
        store.commit_outbox_seal(seal)?;
        assert_eq!(store.outgoing()?.len(), 1);
    }
    Ok(())
}

#[test]
fn compatibility_field_boundaries_preserve_the_full_original() -> Result<()> {
    for v2 in [false, true] {
        for case in [
            "kind",
            "ordered_links",
            "duplicate_link",
            "metadata",
            "nested_extension",
            "null_extension",
        ] {
            let dir = tempfile::tempdir()?;
            let store = fixture(&dir.path().join("preview.db"))?;
            if !v2 {
                store
                    .connection
                    .execute("DELETE FROM meta WHERE key='sync_v2_epoch'", [])?;
            }
            let keys = SessionKeys::from_urk([12; 32])?;
            let mut original = record("unrelated full body")?;
            match case {
                "kind" => original.payload.kind = " Context ".into(),
                "ordered_links" | "duplicate_link" => {
                    original.payload.see_also = vec!["b".into(), "a".into(), "b".into()]
                }
                "metadata" => {
                    original.payload.metadata = serde_json::from_value(json!({
                    "memory_contract":1, "summary":"original", "artifact":{"path":"original"}}))?
                }
                "nested_extension" => {
                    original.payload.unknown_fields.insert(
                        "future".into(),
                        json!({"kept":1,"lost":{"nested":[null,"tail"]}}),
                    );
                }
                _ => {
                    original
                        .payload
                        .unknown_fields
                        .insert("future".into(), json!(null));
                }
            }
            seed(&store, &original)?;
            let mut next = copy(&original);
            next.updated_at = "2026-10-02T00:00:00Z".into();
            match case {
                "kind" => next.payload.kind = "context".into(),
                "ordered_links" => next.payload.see_also.swap(0, 1),
                "duplicate_link" => {
                    next.payload.see_also.pop();
                }
                "metadata" => next.payload.metadata = Default::default(),
                "nested_extension" => {
                    next.payload
                        .unknown_fields
                        .insert("future".into(), json!({"kept":1}));
                }
                _ => next.payload.unknown_fields.clear(),
            }
            apply(&store, &keys, copy(&next), v2)?;
            let saved = snapshots(&store)?;
            assert_eq!(saved.len(), 1, "{case} V2={v2}");
            let blob: StoredMemory = serde_json::from_value(saved[0]["blob"].clone())?;
            assert_eq!(saved_value(&keys, &blob)?, value(&original), "{case}");
            assert_eq!(value(&store.read_record("entry")?.unwrap()), value(&next));
            assert!(store.outgoing()?.is_empty());
        }
    }
    Ok(())
}

#[test]
fn ordinary_old_edits_reparent_delete_and_additions_remain_direct() -> Result<()> {
    for v2 in [false, true] {
        for deleted in [false, true] {
            let dir = tempfile::tempdir()?;
            let store = fixture(&dir.path().join("preview.db"))?;
            if !v2 {
                store
                    .connection
                    .execute("DELETE FROM meta WHERE key='sync_v2_epoch'", [])?;
            }
            let keys = SessionKeys::from_urk([13; 32])?;
            let original = record("old")?;
            seed(&store, &original)?;
            let mut next = copy(&original);
            next.updated_at = "2026-10-02T00:00:00Z".into();
            next.deleted = deleted;
            next.payload.title = "edited".into();
            next.payload.content = "edited full body".into();
            next.payload.parent_id = "reparented".into();
            next.payload.tags = "intentional-new-tag".into();
            next.payload.see_also.push("new".into());
            next.payload
                .unknown_fields
                .insert("future".into(), json!({"new":[null,2]}));
            apply(&store, &keys, copy(&next), v2)?;
            assert_eq!(value(&store.read_record("entry")?.unwrap()), value(&next));
            assert!(snapshots(&store)?.is_empty());
            assert_eq!(store.sync_counts()?, (0, 0, 0));
        }
    }
    Ok(())
}

#[test]
fn compatibility_snapshot_and_cursor_roll_back_with_failed_publication() -> Result<()> {
    for v2 in [false, true] {
        let dir = tempfile::tempdir()?;
        let store = fixture(&dir.path().join("preview.db"))?;
        if !v2 {
            store
                .connection
                .execute("DELETE FROM meta WHERE key='sync_v2_epoch'", [])?;
        }
        let keys = SessionKeys::from_urk([14; 32])?;
        let mut original = record("original")?;
        original.payload.tags = " a, b ".into();
        seed(&store, &original)?;
        let mut next = copy(&original);
        next.payload.tags = "a,b".into();
        store.connection.execute_batch(
            "CREATE TEMP TRIGGER fail_received BEFORE UPDATE ON memories
            BEGIN SELECT raise(ABORT,'synthetic publication failure'); END;",
        )?;
        assert!(apply(&store, &keys, copy(&next), v2)
            .unwrap_err()
            .to_string()
            .contains("synthetic publication failure"));
        assert_eq!(
            value(&store.read_record("entry")?.unwrap()),
            value(&original)
        );
        assert!(snapshots(&store)?.is_empty());
        assert_eq!(
            number(&store, "SELECT count(*) FROM sync_conflict_analysis")?,
            0
        );
        assert!(store
            .meta_get(if v2 { "sync_v2_cursor" } else { "sync_cursor" })?
            .is_none());
        assert_eq!(number(&store, "SELECT count(*) FROM sync_remote_heads")?, 0);
        store
            .connection
            .execute_batch("DROP TRIGGER fail_received")?;
        apply(&store, &keys, next, v2)?;
        assert_eq!(snapshots(&store)?.len(), 1);
    }
    Ok(())
}

#[test]
fn audit17c_nested_only_original_refuses_restore_without_losing_evidence() -> Result<()> {
    for v2 in [false, true] {
        let dir = tempfile::tempdir()?;
        let store = fixture(&dir.path().join("preview.db"))?;
        if !v2 {
            store.connection.execute("DELETE FROM meta WHERE key='sync_v2_epoch'", [])?;
        }
        let keys = SessionKeys::from_urk([43; 32])?;
        let mut original = record("nested original")?;
        original.payload.kind = "knowledge".into();
        original.payload.metadata = serde_json::from_value(json!({"memory_contract":1,
            "artifact":{"future":{"nested":[null,3,"tail"]}}}))?;
        assert!(original.payload.unknown_fields.is_empty());
        seed(&store, &original)?;
        let mut next = copy(&original);
        next.updated_at = "2026-10-02T00:00:00Z".into();
        next.payload.title = "old edit".into();
        next.payload.metadata = Default::default();
        apply(&store, &keys, copy(&next), v2)?;
        let saved = snapshots(&store)?;
        assert_eq!(saved.len(), 1);
        let blob: StoredMemory = serde_json::from_value(saved[0]["blob"].clone())?;
        assert_eq!(saved_value(&keys, &blob)?, value(&original));
        let epoch = saved[0]["epoch"].as_str().unwrap();
        let history = store.sync_history(Some("entry"))?;
        let revision = store.memory_revision()?;
        let error = store.restore_sync_version(&keys, None, Some(1), Some(epoch)).unwrap_err();
        assert!(format!("{error:#}").contains("invalid payload metadata: unsupported_metadata: unknown metadata fields"));
        assert_eq!(value(&store.read_record("entry")?.unwrap()), value(&next));
        assert_eq!(store.memory_revision()?, revision);
        assert_eq!(store.sync_history(Some("entry"))?, history);
        assert_eq!(snapshots(&store)?, saved, "Complete retained original remains recoverable");
    }
    Ok(())
}

#[test]
fn old_shaped_rich_rewrite_is_applied_with_recoverable_original() -> Result<()> {
    for v2 in [false, true] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("preview.db");
        let store = fixture(&path)?;
        if !v2 {
            store
                .connection
                .execute("DELETE FROM meta WHERE key='sync_v2_epoch'", [])?;
        }
        let keys = SessionKeys::from_urk([4; 32])?;
        let mut original = record("full original")?;
        original.payload.kind = "knowledge".into();
        original.payload.see_also = vec!["b".into(), "a".into(), "b".into()];
        original.payload.metadata = serde_json::from_value(json!({"memory_contract":1,
            "summary":"summary", "artifact":{"future":{"nested":[null,3,"tail"]}}}))?;
        original
            .payload
            .unknown_fields
            .insert("future".into(), json!({"nested":[null,2]}));
        seed(&store, &original)?;
        let mut next = copy(&original);
        next.updated_at = "2026-10-02T00:00:00Z".into();
        next.payload.see_also.clear();
        next.payload.metadata = Default::default();
        next.payload.unknown_fields.clear();
        next.payload.title = "old edit".into();
        apply(&store, &keys, copy(&next), v2)?;
        let saved = snapshots(&store)?;
        assert_eq!(saved.len(), 1);
        let blob: StoredMemory = serde_json::from_value(saved[0]["blob"].clone())?;
        assert_eq!(saved_value(&keys, &blob)?, value(&original));
        store.maintain_sync_storage()?;
        drop(store);
        let store = LocalStore::open_existing(&path)?;
        assert_eq!(snapshots(&store)?, saved);
        let epoch = saved[0]["epoch"].as_str().unwrap();
        // The current metadata validator cannot restore opaque nested metadata.
        // This is a separate qualification gap, never permission to lose it.
        assert!(store
            .restore_sync_version(&keys, None, Some(1), Some(epoch))
            .is_err());
        assert_eq!(value(&store.read_record("entry")?.unwrap()), value(&next));
        assert_eq!(snapshots(&store)?.len(), 1);
    }
    Ok(())
}

#[test]
fn deferred_v2_publication_preserves_the_acknowledged_rich_head() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = fixture(&dir.path().join("preview.db"))?;
    let keys = SessionKeys::from_urk([15; 32])?;
    let mut original = record("offline body")?;
    original.payload.tags = " a, b ".into();
    store.put_bound_record(&original)?;
    let seal = store
        .prepare_outbox_seal(&keys, store.outgoing_boundary()?)?
        .unwrap();
    store.commit_outbox_seal(seal)?;
    let pending = store.outgoing()?;
    let mut next = copy(&original);
    next.payload.tags = "a,b".into();
    next.payload.title = "old rewrite".into();
    apply(&store, &keys, copy(&next), true)?;
    assert_eq!(
        value(&store.read_record("entry")?.unwrap()),
        value(&original)
    );
    assert!(snapshots(&store)?.is_empty());
    store.acknowledge(
        &pending,
        &[Receipt {
            op_id: pending[0].op_id.clone(),
            status: "applied".into(),
            stored_rev: 1,
            head_rev: 2,
        }],
        false,
    )?;
    store.materialize_received(&keys)?;
    assert_eq!(value(&store.read_record("entry")?.unwrap()), value(&next));
    let saved = snapshots(&store)?;
    assert_eq!(saved.len(), 1);
    let blob: StoredMemory = serde_json::from_value(saved[0]["blob"].clone())?;
    assert_eq!(saved_value(&keys, &blob)?, value(&original));
    store.materialize_received(&keys)?;
    store.maintain_sync_storage()?;
    assert_eq!(snapshots(&store)?.len(), 1);
    assert!(store.outgoing()?.is_empty());
    Ok(())
}

#[test]
fn unreadable_local_authority_prevents_received_overwrite() -> Result<()> {
    for v2 in [false, true] {
        let dir = tempfile::tempdir()?;
        let store = fixture(&dir.path().join("preview.db"))?;
        if !v2 {
            store
                .connection
                .execute("DELETE FROM meta WHERE key='sync_v2_epoch'", [])?;
        }
        let keys = SessionKeys::from_urk([16; 32])?;
        let original = record("must survive")?;
        seed(&store, &original)?;
        store
            .connection
            .execute("UPDATE memories SET extensions='invalid-json'", [])?;
        let next = record("incoming")?;
        assert!(apply(&store, &keys, next, v2).is_err());
        let persisted: String =
            store
                .connection
                .query_row("SELECT content FROM memories", [], |row| row.get(0))?;
        assert_eq!(persisted, "must survive");
        assert!(store
            .meta_get(if v2 { "sync_v2_cursor" } else { "sync_cursor" })?
            .is_none());
        assert!(snapshots(&store)?.is_empty());
    }
    Ok(())
}
