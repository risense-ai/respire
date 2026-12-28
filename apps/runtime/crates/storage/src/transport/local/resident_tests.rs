use super::*;
use crate::transport::MemoryTransport;

#[test]
fn compound_edit_keeps_its_snapshot_while_another_writer_waits() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("compound.db");
    let store = LocalStore::open(&path)?;
    let original = super::super::tests::sample("one");
    store.put(&original)?;
    let (started, ready) = std::sync::mpsc::channel();
    let (completed, done) = std::sync::mpsc::channel();
    let mut writer = None;
    store.write_transaction(|| {
        let mut latest = store.all(false)?[0].clone();
        let other_path = path.clone();
        writer = Some(std::thread::spawn(move || -> anyhow::Result<()> {
            let other = LocalStore::open_existing(&other_path)?;
            started.send(())?;
            other.meta_set("background-checkpoint", "ready")?;
            completed.send(())?;
            Ok(())
        }));
        ready.recv_timeout(std::time::Duration::from_secs(2))?;
        assert!(matches!(done.recv_timeout(std::time::Duration::from_millis(50)),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)));
        latest.ciphertext = "compound-source".to_owned();
        latest.updated_at = store.edit_stamp(&latest.id)?;
        anyhow::ensure!(store.put(&latest)?, "compound source was not saved");
        Ok(())
    })?;
    writer.ok_or_else(|| anyhow::anyhow!("writer was not started"))?.join()
        .map_err(|_| anyhow::anyhow!("background writer panicked"))??;
    done.recv_timeout(std::time::Duration::from_secs(2))?;
    assert_eq!(store.all(false)?[0].ciphertext, "compound-source");
    assert_eq!(store.meta_get("background-checkpoint")?.as_deref(), Some("ready"));
    Ok(())
}

#[test]
fn stale_preparation_cannot_replace_a_concurrent_write() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("source-check.db");
    let first = LocalStore::open(&path)?;
    let second = LocalStore::open_existing(&path)?;
    let original = super::super::tests::sample("one");
    assert!(first.put_checked(&original, None)?);
    let mut latest = original.clone();
    latest.ciphertext = "new-source".to_owned();
    latest.updated_at = second.edit_stamp(&original.id)?;
    assert!(second.put_checked(&latest, Some(&original.ciphertext))?);
    let mut stale = original.clone();
    stale.updated_at = first.edit_stamp(&original.id)?;
    let error = first.put_checked(&stale, Some(&original.ciphertext)).err()
        .ok_or_else(|| anyhow::anyhow!("stale write unexpectedly succeeded"))?;
    assert!(error.downcast_ref::<MemorySourceChanged>().is_some());
    assert_eq!(first.all(false)?[0].ciphertext, latest.ciphertext);
    assert!(first.put_checked(&super::super::tests::sample("two"), None)?);
    Ok(())
}

#[test]
fn revision_delta_contains_changed_sources_and_tombstones() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = LocalStore::open(&dir.path().join("revision.db"))?;
    let initial = store.retrieval_revision()?;
    store.put_checked(&super::super::tests::sample("one"), None)?;
    store.put_checked(&super::super::tests::sample("two"), None)?;
    let (revision, changed, removed) = store.retrieval_delta(Some(initial))?;
    assert_eq!(changed.len(), 2);
    assert!(removed.is_empty());
    assert!(revision > initial);
    store.forget("one")?;
    let (next, changed, removed) = store.retrieval_delta(Some(revision))?;
    assert!(next > revision);
    assert!(changed.is_empty());
    assert_eq!(removed, vec!["one"]);
    let (_, changed, removed) = store.retrieval_delta(Some(next))?;
    assert!(changed.is_empty() && removed.is_empty());
    Ok(())
}

#[test]
fn diary_conflict_rolls_back_without_deleting_duplicates() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = LocalStore::open(&dir.path().join("diary.db"))?;
    let original = super::super::tests::sample("main");
    let duplicate = super::super::tests::sample("duplicate");
    store.put_checked(&original, None)?;
    store.put_checked(&duplicate, None)?;
    let mut newer = original.clone();
    newer.ciphertext = "concurrent-diary".to_owned();
    newer.updated_at = store.edit_stamp(&original.id)?;
    store.put_checked(&newer, Some(&original.ciphertext))?;
    let error = store.put_diary_checked(&original, &original.ciphertext, &[&duplicate]).err()
        .ok_or_else(|| anyhow::anyhow!("conflicting diary unexpectedly succeeded"))?;
    assert!(error.downcast_ref::<MemorySourceChanged>().is_some());
    let rows = store.all(false)?;
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().any(|row| row.id == "main" && row.ciphertext == newer.ciphertext));
    assert!(rows.iter().any(|row| row.id == "duplicate" && !row.deleted));
    Ok(())
}

#[test]
fn source_only_write_invalidates_old_locators_without_resolving_model() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = LocalStore::open(&dir.path().join("source-only.db"))?;
    // Unusable selection makes a model lookup fail deterministically. Source
    // publication must still succeed; no embedding artifact is being installed.
    store.meta_set(respire_core_sdk::profiles::ACTIVE_SELECTION_KEY, "{invalid")?;
    assert!(store.retrieval_model().is_err());
    let original = super::super::tests::sample("source-only");
    assert!(store.put_checked(&original, None)?);
    for generation in ["current", "previous"] {
        store.connection.execute(
            "INSERT INTO core_artifacts(memory_id,model,source,artifact) VALUES (?1,?2,?3,X'01')",
            params![original.id, generation, original.ciphertext],
        )?;
    }
    let count = || store.connection.query_row(
        "SELECT count(*) FROM core_artifacts WHERE memory_id=?1", [&original.id], |row| row.get::<_, i64>(0),
    );
    let mut latest = original.clone();
    latest.updated_at = store.edit_stamp(&original.id)?;
    assert!(store.put_checked(&latest, Some(&original.ciphertext))?);
    assert_eq!(count()?, 2, "unchanged source must keep both generation locators");
    latest.ciphertext = "fresh-source".into();
    latest.updated_at = store.edit_stamp(&original.id)?;
    assert!(store.put_checked(&latest, Some(&original.ciphertext))?);
    assert_eq!(count()?, 0, "replaced source must retire both stale locators");
    Ok(())
}

#[test]
fn scoped_changes_seek_by_revision() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = LocalStore::open(&dir.path().join("seek.db"))?;
    assert!(store.connection.prepare(CHANGED_IDS).is_err());
    store.connection.execute_batch(LocalStore::RESIDENT_INDEX_SQL)?;
    store.connection.execute_batch(
        "WITH RECURSIVE ids(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM ids WHERE n<100000)
         INSERT INTO retrieval_changes SELECT CAST(n AS TEXT),n FROM ids;",
    )?;
    let mut query = store.connection.prepare(CHANGED_IDS)?;
    let ids = query.query_map([99999], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    assert_eq!(ids, ["100000"]);
    assert_eq!(query.get_status(rusqlite::StatementStatus::FullscanStep), 0);
    Ok(())
}

#[test]
fn structured_diary_delta_excludes_unrelated_rows_and_stale_artifacts() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("diary-delta.db");
    let store = LocalStore::open(&path)?;
    store.install_structured_source()?;
    store.connection.execute_batch(LocalStore::RESIDENT_INDEX_SQL)?;
    let generation = store.active_generation_key()?;
    let head = "x".repeat(500);
    let entry: MemoryEntry = serde_json::from_value(serde_json::json!({
        "id":"diary", "kind":"Context", "tags":["diary"], "title":"Diary",
        "content":format!("{head}old"), "user":"author", "project":"", "computer":"",
        "created_at":"2026-10-10T00:00:00Z", "updated_at":"2026-10-10T00:00:00Z",
        "emotion":0, "importance":"normal", "parent_id":""
    }))?;
    let mut record = respire_protocol::LocalRecord::from_entry(&entry, "route");
    store.put_record(&record)?;
    store.connection.execute(
        "UPDATE memories SET ciphertext='old evidence',nonce='old nonce' WHERE id='diary'", [],
    )?;
    struct FixtureModel;
    impl crate::memory::search::Embedder for FixtureModel {
        fn model_name(&self) -> &str { "m3" }
        fn dims(&self) -> usize { 32 }
        fn prepare(&self, entry: &MemoryEntry) -> Result<respire_core_sdk::Prepared> {
            crate::memory::search::HashingEmbedder::new(self.dims()).prepare(entry)
        }
    }
    store.index_record("diary", &FixtureModel)?;
    assert_eq!(store.light_status_counts(&generation)?.2, 1);
    assert!(store.missing_embedding()?.is_empty());
    let (_, cold, _) = store.resident_delta(None, &generation)?;
    assert_eq!(cold.len(), 1);
    assert!(!cold[0].0.local_artifact.is_empty());
    let (_, other, _) = store.resident_delta(None, "other-generation")?;
    assert!(other[0].0.local_artifact.is_empty());
    assert!(cold[0].0.ciphertext.is_empty());
    assert_eq!(cold[0].0.user, "route");
    assert_eq!(cold[0].1.user, "author");
    assert_eq!(cold[0].1.content, entry.content);
    store.connection.execute("INSERT INTO memories(id,dirty) VALUES('incomplete',0)", [])?;
    assert!(store.resident_delta(None, &generation).is_err());
    let before = store.retrieval_revision()?;
    record.payload.content = format!("{head}new");
    store.put_diary_record_checked(&record, &store.memory_revision()?, &[])?;
    let (revision, updated, removed) = store.resident_delta(Some(before), &generation)?;
    assert!(removed.is_empty());
    assert_eq!(updated.len(), 1);
    assert_eq!(updated[0].0.local_content_head, head);
    assert_eq!(updated[0].1.content, record.payload.content);
    assert!(updated[0].0.local_artifact.is_empty());
    store.index_record(&record.id, &FixtureModel)?;
    let (revision, indexed, removed) = store.resident_delta(Some(revision), &generation)?;
    assert!(removed.is_empty());
    assert_eq!(indexed.len(), 1);
    assert_eq!(indexed[0].1.content, record.payload.content);
    assert!(!indexed[0].0.local_artifact.is_empty());
    assert!(store.forget("diary")?);
    assert!(store.index_record(&record.id, &FixtureModel).unwrap_err().is::<MemorySourceChanged>());
    let (_, updated, removed) = store.resident_delta(Some(revision), &generation)?;
    assert!(updated.is_empty());
    assert_eq!(removed, ["diary"]);
    Ok(())
}
