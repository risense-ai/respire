use super::*;
use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn plaintext_diary_candidate_rejects_a_tail_edit_during_prepare() -> Result<()> {
    let isolate = crate::test_lock::Isolate::new()?;
    let store = LocalStore::open_plaintext(&isolate.path().join("diary.db"))?;
    let provider = core_sdk::search::HashingEmbedder::new(8);
    let (generation, task) = ("fixture-candidate", "fixture-switch");
    let mut candidate = crate::embedding::default_selection()?;
    candidate.generation = generation.into();
    store.queue_selection(&candidate, task)?;
    let source = |text: &str| make_diary_entry("original", text.into(), "2026-10-27T09:00:00Z");
    let mut entry = source("original diary");
    let save = |entry: &MemoryEntry, version| store.put_entry(entry, "fixture", &entry.updated_at, false, version);
    save(&entry, None)?;
    let mut rebuild = |edit| rebuild_candidate_with_progress(
        &store, generation, task, || Ok(()),
        |row| store.index_input(row, |_| anyhow::bail!("unexpected decrypt")),
        |fragment| {
            if edit {
                entry.content.push_str(" late");
                save(&entry, Some(2))?;
            }
            provider.prepare(fragment)
        },
        |action| action(), |_, _| Ok(()),
    );
    rebuild(false)?;
    assert!(!candidate_needs_rebuild(&store, generation)?);
    let keys = SessionKeys::from_urk([37; 32])?;
    let hits = search(&store, &keys, "diary", 5, 4000, false)?;
    let hit = &hits.items[0];
    assert_eq!(hit.source_version, "v:1");
    let read = || read_fragment(&store, &keys, &hit.source_id, &hit.fragment_id, 0, 4000);
    assert_eq!(read()?.items[0].source_version, hit.source_version);
    let changed = source("original diary edited");
    save(&changed, Some(1))?;
    assert!(read().err().context("stale locator accepted")?.is::<FragmentSourceChanged>());
    assert!(candidate_needs_rebuild(&store, generation)?);
    assert!(rebuild(true).unwrap_err().to_string().contains("diary source changed"));
    rebuild(false)?;
    assert!(!candidate_needs_rebuild(&store, generation)?);
    // Interleave a writer between catalog enumeration and the body read.
    let check_stale = |stale: &StoredMemory| -> Result<()> {
        let error = open_diary(&store, &keys, stale).err().context("ineligible diary opened")?;
        assert!(fragment_read_error(error).is::<FragmentSourceChanged>());
        assert!(read().err().context("ineligible fragment returned")?.is::<FragmentSourceChanged>());
        Ok(())
    };
    let stale = store.diary_index_entries()?.remove(0).0;
    let mut promoted = source("private promoted body");
    promoted.importance = "important".into();
    save(&promoted, Some(3))?;
    check_stale(&stale)?;
    save(&changed, Some(4))?;
    let stale = store.diary_index_entries()?.remove(0).0;
    store.put_entry(&changed, "fixture", &changed.updated_at, true, Some(5))?;
    check_stale(&stale)?;
    Ok(())
}

struct CountingEmbedder {
    inner: core_sdk::search::HashingEmbedder,
    prepares: AtomicUsize,
}

impl CountingEmbedder {
    fn new() -> Self {
        Self {
            inner: core_sdk::search::HashingEmbedder::new(8),
            prepares: AtomicUsize::new(0),
        }
    }

    fn count(&self) -> usize {
        self.prepares.load(Ordering::SeqCst)
    }

    fn reset(&self) {
        self.prepares.store(0, Ordering::SeqCst);
    }
}

impl Embedder for CountingEmbedder {
    fn model_name(&self) -> &str {
        self.inner.model_name()
    }

    fn dims(&self) -> usize {
        self.inner.dims()
    }

    fn prepare(&self, entry: &MemoryEntry) -> Result<core_sdk::Prepared> {
        self.prepares.fetch_add(1, Ordering::SeqCst);
        self.inner.prepare(entry)
    }
}

fn make_diary_entry(id: &str, content: String, updated_at: &str) -> MemoryEntry {
    MemoryEntry {
        metadata: Default::default(),
        unknown_fields: Default::default(),
        id: id.into(),
        kind: crate::Kind::Time,
        tags: vec![],
        title: format!("Diary {id}"),
        content,
        user: "synthetic".into(),
        computer: "fixture".into(),
        project: "fixture".into(),
        created_at: "2026-10-27T09:00:00Z".into(),
        updated_at: updated_at.into(),
        emotion: -1.0,
        parent_id: String::new(),
        importance: "trivial".into(),
        device: "fixture".into(),
        modified_by: "fixture".into(),
        supersedes: String::new(),
        superseded_by: String::new(),
        see_also: vec![],
    }
}

fn put_diary(store: &LocalStore, keys: &SessionKeys, entry: &MemoryEntry) -> Result<()> {
    let stored = MemoryEngine::seal(
        keys,
        &core_sdk::search::HashingEmbedder::new(8),
        entry,
        "synthetic",
    )?;
    assert!(store.put(&stored)?);
    Ok(())
}

fn remove_source_core_index_files(root: &std::path::Path, source_id: &str) -> Result<usize> {
    let db = cache(true)?.context("fixture cache missing")?;
    let mut stmt = db.prepare("SELECT artifact FROM diary_artifacts WHERE source_id=?1")?;
    let rows = stmt
        .query_map([source_id], |r| r.get::<_, Vec<u8>>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut removed = 0;
    for raw in rows {
        if let Some(identity) = raw.strip_prefix(b"rsi1:") {
            let file = root
                .join("core-index")
                .join(std::str::from_utf8(identity)?);
            if file.is_file() {
                std::fs::remove_file(file)?;
                removed += 1;
            }
        }
    }
    Ok(removed)
}

#[test]
fn index_missing_checks_metadata_without_disk_hash_reads_and_fails_closed_on_corrupt_cache(
) -> Result<()> {
    let isolate = crate::test_lock::Isolate::new()?;
    let store = LocalStore::open(&isolate.path().join("diary.db"))?;
    let keys = SessionKeys::from_urk([41; 32])?;
    let provider = CountingEmbedder::new();
    let active_gen = core_sdk::generation_key(&store.retrieval_model()?)?;

    // Empty store requires no rebuild.
    assert!(!index_missing(&store)?);

    let first = make_diary_entry("diary-1", "first day entry".into(), "2026-10-27T09:00:00Z");
    put_diary(&store, &keys, &first)?;
    assert!(index_missing(&store)?);

    rebuild(&store, &keys, &provider, || Ok(()), |action| action())?;
    // Align generation key with the store's active retrieval_model ("m3") to test public entrypoints.
    {
        let db = writable_cache(&cache_path())?;
        db.execute(
            "UPDATE diary_artifacts SET generation=?1",
            params![active_gen],
        )?;
    }
    assert!(!index_missing(&store)?);
    assert!(!needs_rebuild(&store)?);

    // Deleting on-disk core-index files proves index_missing stays SQL/metadata-only
    // while deep needs_rebuild still detects missing artifact payloads.
    let removed = remove_source_core_index_files(isolate.path(), "diary-1")?;
    assert!(removed > 0);
    assert!(needs_rebuild(&store)?);
    assert!(!index_missing(&store)?);

    // Source edits, stale generation, empty blobs, corrupt DB, and deleted diaries all trigger rebuild.
    let edited = make_diary_entry(
        "diary-1",
        "first day entry updated".into(),
        "2026-10-27T10:00:00Z",
    );
    put_diary(&store, &keys, &edited)?;
    assert!(index_missing(&store)?);

    rebuild(&store, &keys, &provider, || Ok(()), |action| action())?;
    {
        let db = writable_cache(&cache_path())?;
        db.execute(
            "UPDATE diary_artifacts SET generation=?1",
            params![active_gen],
        )?;
    }
    assert!(!index_missing(&store)?);

    // Stale generation in diary_artifacts must be detected.
    {
        let db = writable_cache(&cache_path())?;
        db.execute("UPDATE diary_artifacts SET generation='stale-gen'", [])?;
    }
    assert!(index_missing(&store)?);

    {
        let db = writable_cache(&cache_path())?;
        db.execute(
            "UPDATE diary_artifacts SET generation=?1",
            params![active_gen],
        )?;
    }
    assert!(!index_missing(&store)?);

    // Empty artifact blob must be detected.
    {
        let db = writable_cache(&cache_path())?;
        db.execute("UPDATE diary_artifacts SET artifact=X''", [])?;
    }
    assert!(index_missing(&store)?);

    // Corrupt derived SQLite file must fail closed (request rebuild).
    std::fs::write(cache_path(), b"corrupt derived cache")?;
    assert!(index_missing(&store)?);

    // Removing the diary leaves obsolete rows that still request cleanup.
    rebuild(&store, &keys, &provider, || Ok(()), |action| action())?;
    {
        let db = writable_cache(&cache_path())?;
        db.execute(
            "UPDATE diary_artifacts SET generation=?1",
            params![active_gen],
        )?;
    }
    assert!(!index_missing(&store)?);
    assert!(store.forget("diary-1")?);
    assert!(index_missing(&store)?);
    Ok(())
}

#[test]
fn rebuild_incremental_skips_unchanged_diaries_and_noop_prune_commits() -> Result<()> {
    let isolate = crate::test_lock::Isolate::new()?;
    let store = LocalStore::open(&isolate.path().join("diary.db"))?;
    let keys = SessionKeys::from_urk([43; 32])?;
    let provider = CountingEmbedder::new();

    let diary_a = make_diary_entry(
        "diary-a",
        "historical diary content ".repeat(60),
        "2026-10-26T09:00:00Z",
    );
    let mut diary_b = make_diary_entry(
        "diary-b",
        "today diary initial content".into(),
        "2026-10-27T09:00:00Z",
    );
    put_diary(&store, &keys, &diary_a)?;
    put_diary(&store, &keys, &diary_b)?;

    rebuild_incremental_with_progress(
        &store,
        &keys,
        &provider,
        || Ok(()),
        |action| action(),
        |_| Ok(()),
    )?;
    let initial_prepares = provider.count();
    assert!(initial_prepares >= 3);

    // Second pass with zero source changes: zero prepares, zero per-source/prune write commits,
    // and monotonic 0..=N fragment progress accounting preserved.
    provider.reset();
    let commits = AtomicUsize::new(0);
    let mut progress = Vec::new();
    rebuild_incremental_with_progress(
        &store,
        &keys,
        &provider,
        || Ok(()),
        |action| {
            commits.fetch_add(1, Ordering::SeqCst);
            action()
        },
        |done| {
            progress.push(done);
            Ok(())
        },
    )?;
    assert_eq!(provider.count(), 0);
    assert_eq!(
        commits.load(Ordering::SeqCst),
        1,
        "unchanged rebuild should only guard cache initialization, not per-source or prune commits"
    );
    assert_eq!(progress, (0..=initial_prepares).collect::<Vec<_>>());

    // Delete only unchanged diary-a's core-index files to prove incremental rebuild does NOT run
    // index_ready on unchanged historical diaries when only diary-b changes.
    let removed = remove_source_core_index_files(isolate.path(), "diary-a")?;
    assert!(removed >= 2);
    diary_b.content = "today diary updated content".into();
    diary_b.updated_at = "2026-10-27T10:00:00Z".into();
    put_diary(&store, &keys, &diary_b)?;

    provider.reset();
    commits.store(0, Ordering::SeqCst);
    rebuild_incremental_with_progress(
        &store,
        &keys,
        &provider,
        || Ok(()),
        |action| {
            commits.fetch_add(1, Ordering::SeqCst);
            action()
        },
        |_| Ok(()),
    )?;
    assert_eq!(
        provider.count(),
        1,
        "only the newly appended diary-b fragment should be prepared; diary-a must be skipped"
    );
    assert_eq!(
        commits.load(Ordering::SeqCst),
        3,
        "expected cache open + 1 fragment insert + 1 diary-b source commit (no unchanged diary-a or noop prune commit)"
    );
    Ok(())
}

#[test]
fn rebuild_progress_and_cancellation_precede_source_work() -> Result<()> {
    for incremental in [false, true] {
        for stop_after in [0, 1] {
            let isolate = crate::test_lock::Isolate::new()?;
            let store = LocalStore::open(&isolate.path().join("diary.db"))?;
            let keys = SessionKeys::from_urk([43; 32])?;
            let provider = CountingEmbedder::new();
            for id in ["diary-a", "diary-b", "diary-c"] {
                put_diary(
                    &store,
                    &keys,
                    &make_diary_entry(id, "one fragment".into(), "2026-10-27T09:00:00Z"),
                )?;
            }

            take_rebuild_work_counts();
            let commits = Cell::new(0);
            let check = || {
                // Cache initialization, one artifact, then the first source checkpoint.
                anyhow::ensure!(commits.get() < 3, "cancel before next source");
                Ok(())
            };
            let commit = |action: &mut dyn FnMut() -> Result<()>| {
                action()?;
                commits.set(commits.get() + 1);
                Ok(())
            };
            let mut updates = Vec::new();
            let mut progress = |done, total| {
                if updates.is_empty() {
                    assert_eq!((done, total), (0, None));
                    assert_eq!(take_rebuild_work_counts(), (0, 0));
                }
                updates.push((done, total));
                anyhow::ensure!(stop_after != 0, "cancel at startup");
                Ok(())
            };
            let result = if incremental {
                rebuild_incremental_with_progress(&store, &keys, &provider, check, commit, |done| {
                    progress(done, None)
                })
            } else {
                rebuild_with_progress(&store, &keys, &provider, check, commit, progress)
            };
            let expected = if stop_after == 0 {
                "cancel at startup"
            } else {
                "cancel before next source"
            };
            assert_eq!(result.unwrap_err().to_string(), expected);
            assert_eq!(take_rebuild_work_counts(), (stop_after, stop_after));
            assert_eq!(
                updates,
                (0..=stop_after).map(|done| (done, None)).collect::<Vec<_>>()
            );
        }
    }
    Ok(())
}

#[test]
fn hybrid_search_requests_deep_repair_when_on_disk_diary_artifact_is_missing() -> Result<()> {
    let isolate = crate::test_lock::Isolate::new()?;
    let store = LocalStore::open(&isolate.path().join("diary.db"))?;
    let keys = SessionKeys::from_urk([47; 32])?;
    let provider = CountingEmbedder::new();
    let active_gen = core_sdk::generation_key(&store.retrieval_model()?)?;

    let entry = make_diary_entry(
        "diary-repair",
        "repairable needle entry".into(),
        "2026-10-27T09:00:00Z",
    );
    put_diary(&store, &keys, &entry)?;
    rebuild(&store, &keys, &provider, || Ok(()), |action| action())?;
    {
        let db = writable_cache(&cache_path())?;
        db.execute(
            "UPDATE diary_artifacts SET generation=?1",
            params![active_gen],
        )?;
    }

    // Drain any pre-existing repair token from sibling tests before asserting transitions.
    if let Some(token) = deep_repair_token() {
        mark_deep_repair_completed(token);
    }
    assert!(deep_repair_token().is_none());

    // Delete on-disk core-index file while leaving SQLite rows intact.
    let removed = remove_source_core_index_files(isolate.path(), "diary-repair")?;
    assert!(removed > 0);
    assert!(!index_missing(&store)?);

    // Hybrid search detects missing artifact, falls back cleanly, and arms a deep repair token.
    let result = search(&store, &keys, "needle", 5, 4000, true)?;
    assert_eq!(result.items.len(), 1);
    assert!(!result.semantic_ready);
    assert!(result.pending_fragments > 0);
    let token = deep_repair_token().context("expected deep repair token after missing artifact")?;

    // Completing deep rebuild restores the on-disk file and clears the token.
    rebuild_with_progress(&store, &keys, &provider, || Ok(()), |action| action(), |_, _| Ok(()))?;
    {
        let db = writable_cache(&cache_path())?;
        db.execute(
            "UPDATE diary_artifacts SET generation=?1",
            params![active_gen],
        )?;
    }
    mark_deep_repair_completed(token);
    assert!(deep_repair_token().is_none());
    assert!(!needs_rebuild(&store)?);
    Ok(())
}
