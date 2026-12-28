#![cfg(test)]

use super::*;
use anyhow::Context;
use respire_protocol::{LocalRecord, MemoryEntry, MemoryQuery};
use respire_storage::transport::MemoryTransport;

fn pending_record(id: &str, title: &str) -> Result<LocalRecord> {
    let stamp = "2026-10-10T00:00:00Z";
    let entry: MemoryEntry = serde_json::from_value(serde_json::json!({
        "id":id,"kind":"Context","tags":[],"title":title,"content":format!("{}resident regression keyword", "synthetic prefix ".repeat(64)),
        "user":"test","computer":"test","project":"","created_at":stamp,"updated_at":stamp,
        "emotion":0,"parent_id":"","importance":"important"
    }))?;
    Ok(LocalRecord::from_entry(&entry, "test"))
}

fn recall(lease: &respire_core_sdk::ResidentLease) -> Result<Vec<MemoryEntry>> {
    query(lease, "resident regression keyword")
}

fn query(lease: &respire_core_sdk::ResidentLease, term: &str) -> Result<Vec<MemoryEntry>> {
    let _scope = lease.enter();
    let provider = respire_core_sdk::bge::BgeEmbedder::load_model("m3")?;
    respire_core_sdk::query(&provider, &[], &MemoryQuery::new(term).limit(5), "plain")
}

#[test]
fn unchanged_catalog_reuses_arcs_and_old_readers_survive_updates_and_deletes() -> Result<()> {
    let _guard = crate::test_lock::guard();
    clear()?;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("resident.db");
    let store = crate::test_store::create(&path, "test")?;
    let original = pending_record("one", "before")?;
    store.put_record(&original)?;
    let (first, pending, old_lease) = recall_catalog(&store)?;
    assert_eq!(pending, 1);
    assert!(first[0].ciphertext.is_empty());
    assert_eq!(first[0].ciphertext.capacity(), 0);
    assert_eq!(first[0].nonce.capacity(), 0);
    assert_eq!(first[0].embedding_enc.capacity(), 0);
    let (same, _, same_lease) = recall_catalog(&store)?;
    assert!(Arc::ptr_eq(&first, &same));
    assert!(Arc::ptr_eq(&old_lease, &same_lease));
    clear()?;
    drop(store);
    let store = LocalStore::open_preview(&path)?;
    let (_, _, restarted) = recall_catalog(&store)?;
    for lease in [&old_lease, &restarted] {
        let hits = recall(lease)?;
        assert_eq!(hits.iter().map(|hit| hit.id.as_str()).collect::<Vec<_>>(), ["one"]);
        assert_eq!(hits[0].content, original.payload.content);
    }
    let mut newer = pending_record("one", "before")?;
    newer.payload.content = newer.payload.content.replace("keyword", "zirconium");
    store.put_record(&newer)?;
    let (_, _, edited) = recall_catalog(&store)?;
    assert!(query(&restarted, "zirconium")?.is_empty());
    assert!(query(&edited, "keyword")?.is_empty());
    let hits = query(&edited, "zirconium")?;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, "one");
    assert_eq!(hits[0].content, newer.payload.content);
    newer.payload.title = "after".into();
    store.put_record(&newer)?;
    let (refreshed, _, new_lease) = recall_catalog(&store)?;
    assert_eq!(refreshed[0].ciphertext.capacity(), 0);
    assert_eq!(refreshed[0].nonce.capacity(), 0);
    assert_eq!(refreshed[0].embedding_enc.capacity(), 0);
    std::thread::scope(|scope| -> Result<()> {
        let readers = (0..4).map(|_| scope.spawn(|| -> Result<()> {
            assert_eq!(recall(&old_lease)?.first().context("old concurrent reader empty")?.title, "before");
            assert_eq!(query(&new_lease, "zirconium")?.first().context("new concurrent reader empty")?.title, "after");
            Ok(())
        })).collect::<Vec<_>>();
        for reader in readers { reader.join().map_err(|_| anyhow::anyhow!("concurrent reader panicked"))??; }
        Ok(())
    })?;
    let old_entry = recall(&old_lease)?.into_iter().next().context("retained pending snapshot was not recalled")?;
    assert_eq!(old_entry.title, "before");
    assert_eq!(old_entry.content, original.payload.content);
    assert_eq!(query(&new_lease, "zirconium")?.first().context("updated pending snapshot was not recalled")?.title, "after");
    store.forget("one")?;
    let (empty, pending, empty_lease) = recall_catalog(&store)?;
    assert!(empty.is_empty());
    assert_eq!(pending, 0);
    assert!(query(&empty_lease, "zirconium")?.is_empty());
    clear()?;
    drop(store);
    let reopened = LocalStore::open_preview(&path)?;
    let (_, _, deleted) = recall_catalog(&reopened)?;
    assert!(query(&deleted, "zirconium")?.is_empty());
    let old_entry = recall(&old_lease)?.into_iter().next().context("retained pending snapshot was not recalled")?;
    assert_eq!(old_entry.title, "before");
    assert_eq!(old_entry.content, original.payload.content);
    clear()?;
    Ok(())
}

/// A reader-owned generation survives publication and cache clear on another thread.
#[test]
fn concurrent_reader_survives_refresh_and_clear_with_full_body() -> Result<()> {
    let _guard = crate::test_lock::guard();
    clear()?;
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("concurrent-resident.db");
    let store = crate::test_store::create(&path, "test")?;
    let original = pending_record("threaded", "before")?;
    store.put_record(&original)?;
    let expected = original.payload.content;
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let (phase_tx, phase_rx) = std::sync::mpsc::channel();
    std::thread::scope(|scope| -> Result<()> {
        let reader_path = path.clone();
        let reader = scope.spawn(move || -> Result<()> {
            let reader_store = LocalStore::open_preview(&reader_path)?;
            let (catalog, _, lease) = recall_catalog(&reader_store)?;
            ready_tx.send(())?;
            for _ in 0..2 {
                phase_rx.recv_timeout(std::time::Duration::from_secs(5))?;
                let entry = recall(&lease)?.into_iter().next().context("retained reader empty")?;
                assert_eq!(entry.title, "before");
                assert_eq!(entry.content, expected);
                assert_eq!(catalog[0].ciphertext.capacity(), 0);
                ready_tx.send(())?;
            }
            Ok(())
        });
        ready_rx.recv_timeout(std::time::Duration::from_secs(5))?;
        store.put_record(&pending_record("threaded", "after")?)?;
        let (_, _, fresh) = recall_catalog(&store)?;
        assert_eq!(recall(&fresh)?.first().context("fresh reader empty")?.title, "after");
        phase_tx.send(())?;
        ready_rx.recv_timeout(std::time::Duration::from_secs(5))?;
        clear()?;
        let (_, _, rebuilt) = recall_catalog(&store)?;
        assert_eq!(recall(&rebuilt)?.first().context("rebuilt reader empty")?.title, "after");
        phase_tx.send(())?;
        ready_rx.recv_timeout(std::time::Duration::from_secs(5))?;
        reader.join().map_err(|_| anyhow::anyhow!("retained reader panicked"))??;
        Ok(())
    })?;
    clear()?;
    Ok(())
}

#[test]
fn indexed_record_recall_follows_tail_edit_and_removal_across_restart() -> Result<()> {
    use respire_core_sdk::{profiles, search::HashingEmbedder};
    let _guard = crate::test_lock::guard();
    clear()?;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("indexed.db");
    let store = crate::test_store::create(&path, "test")?;
    let model = "test-hash:32";
    let mut selection: profiles::Selection = serde_json::from_value(serde_json::json!({
        "model":model, "backend":"onnx", "engine":"cpu",
        "profile":{"id":model, "onnx":{"input_ids":"input_ids"},
            "embedding":{"model_id":model,"revision":"fixture","dimensions":32,
                "max_tokens":32,"pooling":"mean","normalize":true,"query_prefix":"","document_prefix":""},
            "weights":{"path":"unused","size":1,"sha256":"0".repeat(64)},
            "tokenizer":{"path":"unused","size":1,"sha256":"0".repeat(64)}},
        "backend_profile":{"id":"onnx","backend":"onnx"}
    }))?;
    selection.generation = profiles::generation_key_for_profile(&selection)?;
    store.activate_selection(&selection, &store.memory_revision()?)?;
    let provider = HashingEmbedder::new(32);
    let rebuild = |store: &LocalStore| {
        store.rebuild_local_index(|| panic!("unexpected vault read"), &provider, model, false, |_, _| Ok(()))
    };
    let hits = |store: &LocalStore, term: &str| -> Result<Vec<MemoryEntry>> {
        let (_, pending, lease) = recall_catalog(store)?;
        assert_eq!(pending, 0);
        let _scope = lease.enter();
        respire_core_sdk::query(&provider, &[], &MemoryQuery::new(term).limit(5), "plain")
    };
    let mut record = pending_record("indexed", "fixture")?;
    store.put_record(&record)?;
    assert_eq!(rebuild(&store)?, 1);
    assert_eq!(hits(&store, "keyword")?[0].id, "indexed");
    clear()?;
    drop(store);
    let store = LocalStore::open_preview(&path)?;
    assert_eq!(hits(&store, "keyword")?[0].id, "indexed");
    record.payload.content = record.payload.content.replace("keyword", "zirconium");
    store.put_record(&record)?;
    assert_eq!(recall_catalog(&store)?.1, 1);
    assert_eq!(rebuild(&store)?, 1);
    let updated = hits(&store, "zirconium")?;
    assert_eq!(updated.len(), 1);
    assert_eq!(updated[0].id, "indexed");
    assert_eq!(updated[0].content, record.payload.content);
    assert!(store.forget("indexed")?);
    assert!(hits(&store, "zirconium")?.is_empty());
    clear()?;
    drop(store);
    let store = LocalStore::open_preview(&path)?;
    assert!(hits(&store, "zirconium")?.is_empty());
    clear()
}

#[test]
fn authorized_recall_reuses_unchanged_entries_and_scopes_edits() -> Result<()> {
    let isolate = crate::test_lock::Isolate::new()?;
    clear()?;
    let path = isolate.path().join("authorized.db");
    let store = crate::test_store::create(&path, "test")?;
    let mut edited = pending_record("edited", "first")?;
    store.put_record(&edited)?;
    for index in 0..64 {
        store.put_record(&pending_record(&format!("stable-{index}"), "control")?)?;
    }
    let mut foreign = pending_record("foreign", "other owner")?;
    foreign.user = "another".into();
    store.put_record(&foreign)?;
    let review = crate::review::ReviewService::new(&store, "test")?;
    let first = review.recall_source()?;
    assert_eq!(first.entries().count(), 65);
    let control = first.entries().find(|e| e.id == "stable-1").unwrap();
    let generation = store.active_generation_key()?;
    let delta = || store.authorized_recall_delta("test", &generation, Some(first.revision), None);
    assert!(delta()?.rows.is_empty());
    let warm = review.recall_source()?;
    assert!(Arc::ptr_eq(&first, &warm));
    assert!(std::ptr::eq(control, warm.entries().find(|e| e.id == "stable-1").unwrap()));
    edited.payload.content.push_str(" tailchange");
    store.put_record(&edited)?;
    let changes = delta()?;
    assert_eq!(changes.rows.len(), 1);
    assert_eq!(changes.rows[0].0.id, "edited");
    let changed = review.recall_source()?;
    assert!(std::ptr::eq(control, changed.entries().find(|e| e.id == "stable-1").unwrap()));
    assert_eq!(query(&changed.lease, "tailchange")?[0].id, "edited");
    assert!(changed.entries().any(|e| e.content.ends_with("tailchange")));
    assert!(!first.entries().any(|e| e.content.ends_with("tailchange")));
    assert!(store.forget_memory_exact("edited")?);
    let removed = review.recall_source()?;
    assert!(query(&removed.lease, "tailchange")?.iter().all(|entry| entry.id != "edited"));
    assert_eq!(removed.entries().count(), 64);
    assert!(!removed.entries().any(|e| e.id == "edited"));
    let other = crate::review::ReviewService::new(&store, "another")?.recall_source()?;
    assert_eq!(other.entries().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["foreign"]);
    clear()?;
    Ok(())
}
