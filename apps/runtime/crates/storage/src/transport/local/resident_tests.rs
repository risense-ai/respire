use super::*;
use crate::transport::MemoryTransport;
use rusqlite::params;

fn local_entry(id: &str) -> anyhow::Result<crate::MemoryEntry> {
    Ok(serde_json::from_value(serde_json::json!({"id":id,"kind":"Context","tags":[],
        "title":id,"content":"original body","user":"author","computer":"","project":"",
        "created_at":"2026-12-01T00:00:00Z","updated_at":"2026-12-01T00:00:00Z",
        "emotion":-1,"parent_id":"","importance":"important"}))?)
}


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
    let first = LocalStore::open_plaintext(&path)?;
    let second = LocalStore::open_plaintext(&path)?;
    let original = local_entry("one")?;
    let version = first.put_entry(&original, "owner", &original.updated_at, false, None, &[])?;
    let mut latest = original.clone();
    latest.content = "new-source".to_owned();
    latest.updated_at = second.edit_stamp(&original.id)?;
    second.put_entry(&latest, "owner", &latest.updated_at, false, Some(version), &[])?;
    let mut stale = original.clone();
    stale.updated_at = first.edit_stamp(&original.id)?;
    let error = first.put_entry(&stale, "owner", &stale.updated_at, false, Some(version), &[]).err()
        .ok_or_else(|| anyhow::anyhow!("stale write unexpectedly succeeded"))?;
    assert!(error.downcast_ref::<MemorySourceChanged>().is_some());
    assert_eq!(first.entry_record("one")?.ok_or_else(|| anyhow::anyhow!("local source missing"))?.entry.content, latest.content);
    first.put_entry(&local_entry("two")?, "owner", &original.updated_at, false, None, &[])?;
    Ok(())
}

#[test]
fn revision_delta_contains_changed_sources_and_tombstones() -> anyhow::Result<()> {
    let mut steps = Vec::new();
    for count in [500, 5000] {
    let dir = tempfile::tempdir()?;
    let store = LocalStore::open_plaintext(&dir.path().join("revision.db"))?;
    store.connection.execute("WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM n WHERE x<?1)
        INSERT INTO memories(id,content,tags,dirty) SELECT printf('prefix-%06d',x),'','[]',0 FROM n", [count])?;
    let initial = store.retrieval_revision()?;
    let mut entry: crate::MemoryEntry = serde_json::from_value(serde_json::json!({
        "id":"one","kind":"Context","tags":[],"title":"Delta fixture","content":"",
        "user":"owner","computer":"","project":"","parent_id":"","emotion":-1,
        "created_at":"2026-12-01T00:00:00Z","updated_at":"2026-12-01T00:00:00Z"
    }))?;
    entry.content = format!("{}old tail", "\u{8bb0}\u{5fc6}\u{1f680}".repeat(600));
    store.put_entry(&entry, "owner", &entry.updated_at, false, None, &[])?;
    let mut other = entry.clone();
    other.id = "two".into();
    store.put_entry(&other, "owner", &other.updated_at, false, None, &[])?;
    let (revision, changed, removed) = store.retrieval_delta(Some(initial))?;
    assert_eq!(changed.len(), 2);
    assert!(removed.is_empty());
    assert!(revision > initial);
    entry.content = format!("{}new \u{5c3e}\u{90e8}", "\u{8bb0}\u{5fc6}\u{1f680}".repeat(600));
    store.put_entry(&entry, "owner", &entry.updated_at, false, Some(1), &[])?;
    let visits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let observed = visits.clone();
    store.connection.progress_handler(1, Some(move || { observed.fetch_add(1, std::sync::atomic::Ordering::Relaxed); false }));
    let delta = store.retrieval_delta(Some(revision));
    store.connection.progress_handler(0, None::<fn() -> bool>);
    steps.push(visits.load(std::sync::atomic::Ordering::Relaxed));
    let (revision, edited, removed) = delta?;
    assert_eq!(edited.len(), 1);
    assert_eq!(edited[0].version, 2);
    assert_eq!(edited[0].entry.content, entry.content);
    assert!(removed.is_empty());
    store.forget("one")?;
    let (next, changed, removed) = store.retrieval_delta(Some(revision))?;
    assert!(next > revision);
    assert!(changed.is_empty());
    assert_eq!(removed, vec!["one"]);
    let (_, changed, removed) = store.retrieval_delta(Some(next))?;
    assert!(changed.is_empty() && removed.is_empty());
    }
    eprintln!("One-edit resident VM instructions with unrelated rows 500/5000: {steps:?}");
    assert_eq!(steps[0], steps[1]);
    Ok(())
}

#[test]
fn diary_conflict_rolls_back_without_deleting_duplicates() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = LocalStore::open_plaintext(&dir.path().join("diary.db"))?;
    let original = local_entry("main")?;
    let duplicate = local_entry("duplicate")?;
    store.put_entry(&original, "owner", &original.updated_at, false, None, &[])?;
    store.put_entry(&duplicate, "owner", &duplicate.updated_at, false, None, &[])?;
    let captured = store.entry_record(&original.id)?.ok_or_else(|| anyhow::anyhow!("diary source missing"))?;
    let duplicate = store.entry_record(&duplicate.id)?.ok_or_else(|| anyhow::anyhow!("diary duplicate missing"))?;
    let mut newer = original.clone();
    newer.content = "concurrent-diary".to_owned();
    newer.updated_at = store.edit_stamp(&original.id)?;
    store.put_entry(&newer, "owner", &newer.updated_at, false, Some(captured.version), &[])?;
    let error = store.put_diary_entry(&original, &captured, &[&duplicate], &[]).err()
        .ok_or_else(|| anyhow::anyhow!("conflicting diary unexpectedly succeeded"))?;
    assert!(error.downcast_ref::<MemorySourceChanged>().is_some());
    let rows = store.entry_records(false)?;
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().any(|row| row.entry.id == "main" && row.entry.content == newer.content));
    assert!(rows.iter().any(|row| row.entry.id == "duplicate" && !row.memory.deleted));
    Ok(())
}

#[test]
fn source_only_write_invalidates_old_locators_without_resolving_model() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = LocalStore::open_plaintext(&dir.path().join("source-only.db"))?;
    // Unusable selection makes a model lookup fail deterministically. Source
    // publication must still succeed; no embedding artifact is being installed.
    store.meta_set(respire_core_sdk::profiles::ACTIVE_SELECTION_KEY, "{invalid")?;
    assert!(store.retrieval_model().is_err());
    let original = local_entry("source-only")?;
    let version = store.put_entry(&original, "owner", &original.updated_at, false, None, &[])?;
    for generation in ["current", "previous"] {
        store.connection.execute(
            "INSERT INTO core_artifacts(memory_id,model,source,artifact) VALUES (?1,?2,?3,X'01')",
            params![original.id, generation, version.to_string()],
        )?;
    }
    let count = || store.connection.query_row(
        "SELECT count(*) FROM core_artifacts WHERE memory_id=?1", [&original.id], |row| row.get::<_, i64>(0),
    );
    let mut latest = original.clone();
    assert_eq!(store.put_entry(&latest, "owner", &latest.updated_at, false, Some(version), &[])?, version);
    assert_eq!(count()?, 2, "unchanged source must keep both generation locators");
    latest.content = "fresh-source".into();
    latest.updated_at = store.edit_stamp(&original.id)?;
    store.put_entry(&latest, "owner", &latest.updated_at, false, Some(version), &[])?;
    assert_eq!(count()?, 0, "replaced source must retire both stale locators");
    Ok(())
}
