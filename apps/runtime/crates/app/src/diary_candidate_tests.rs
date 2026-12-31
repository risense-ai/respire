use super::*;
use serde_json::json;
use std::cell::Cell;

fn source(id: &str, content: &str) -> Result<MemoryEntry> {
    Ok(serde_json::from_value(json!({
        "id": id, "kind": "Time", "tags": [], "title": "Synthetic diary",
        "content": content, "user": "fixture", "computer": "fixture", "project": "fixture",
        "created_at": "2026-10-27T09:00:00Z", "updated_at": "2026-10-27T09:00:00Z",
        "emotion": -1, "parent_id": "", "importance": "trivial"
    }))?)
}

fn put(store: &LocalStore, keys: &SessionKeys, entry: &MemoryEntry) -> Result<()> {
    assert!(store.put(&MemoryEngine::seal_for_indexing(keys, entry, "fixture")?)?);
    Ok(())
}

fn raw_artifact(
    root: &std::path::Path,
    prepared: core_sdk::Prepared,
) -> Result<core_sdk::Prepared> {
    let locator = prepared
        .artifact
        .strip_prefix(b"rsi1:")
        .context("fixture locator missing")?;
    let artifact = std::fs::read(root.join("core-index").join(std::str::from_utf8(locator)?))?;
    assert!(!artifact.is_empty() && !artifact.starts_with(b"rsi1:"));
    Ok(core_sdk::Prepared { artifact })
}

fn selection(model: &str, generation: &str) -> Result<core_sdk::profiles::Selection> {
    Ok(serde_json::from_value(json!({
        "model": model, "backend": "remote", "engine": "cpu", "generation": generation,
        "profile": {"id": model, "embedding": {
            "model_id": model, "revision": "r1", "dimensions": 8, "max_tokens": 32,
            "pooling": "sentence_embedding", "normalize": true, "query_prefix": "", "document_prefix": ""
        }},
        "backend_profile": {"id": "remote", "backend": "host_transport", "provider": "fixture", "protocol": "openai_embeddings"}
    }))?)
}

#[test]
fn plaintext_diary_candidate_rejects_a_tail_edit_during_prepare() -> Result<()> {
    let isolate = crate::test_lock::Isolate::new()?;
    let store = LocalStore::open_plaintext(&isolate.path().join("diary.db"))?;
    let provider = core_sdk::search::HashingEmbedder::new(8);
    let (generation, task) = ("fixture-candidate", "fixture-switch");
    store.queue_selection(&selection("candidate", generation)?, task)?;
    let mut entry = source("original", "original diary")?;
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
    let changed = source("original", "original diary edited")?;
    save(&changed, Some(1))?;
    assert!(read().err().context("stale locator accepted")?.is::<FragmentSourceChanged>());
    assert!(candidate_needs_rebuild(&store, generation)?);
    assert!(rebuild(true).unwrap_err().to_string().contains("diary source changed"));
    rebuild(false)?;
    assert!(!candidate_needs_rebuild(&store, generation)?);
    Ok(())
}

#[test]
fn diary_candidate_resumes_fragments_and_catches_up_without_touching_incumbents() -> Result<()> {
    let isolate = crate::test_lock::Isolate::new()?;
    let library = isolate.path().join("diary.db");
    let store = LocalStore::open(&library)?;
    let keys = SessionKeys::from_urk([37; 32])?;
    let provider = core_sdk::search::HashingEmbedder::new(8);
    let generation = "fixture-candidate";
    let task_id = "fixture-switch";
    let active = selection(provider.model_name(), "fixture-incumbent")?;
    let active_wire = serde_json::to_string(&active)?;
    store.meta_set(core_sdk::profiles::ACTIVE_SELECTION_KEY, &active_wire)?;
    store.queue_selection(&selection("candidate", generation)?, task_id)?;
    let opened = Cell::new(0);
    let open = |row: &StoredMemory| {
        opened.set(opened.get() + 1);
        store.index_input(row, |row| MemoryEngine::open(&keys, row))
    };
    let incumbent_paths = [cache_path(), candidate_cache_path(&active.generation)?];
    for path in &incumbent_paths {
        let sql = "INSERT INTO diary_sources VALUES('incumbent','original')";
        writable_cache(path)?.execute(sql, [])?;
    }
    let incumbents = incumbent_paths
        .iter()
        .map(std::fs::read)
        .collect::<std::io::Result<Vec<_>>>()?;
    let path = candidate_cache_path(generation)?;
    let filename = format!("diary-fragments-{}.db", digest(generation));
    assert_eq!(path, cache_path().with_file_name(filename));
    assert!(incumbent_paths.iter().all(|incumbent| incumbent != &path));
    let db = writable_cache(&path)?;
    assert!(!candidate_needs_rebuild(&store, generation)?);
    let orphan = "INSERT INTO diary_artifacts VALUES('orphan','missing',?1,x'')";
    db.execute(orphan, [generation])?;
    assert!(candidate_needs_rebuild(&store, generation)?);
    db.execute("DELETE FROM diary_artifacts", [])?;
    let content = "first diary record\n[10:00] stable second record";
    let mut original = source("original", content)?;
    put(&store, &keys, &original)?;
    let sources = store.active_diary_entries(None, |_| String::new())?;
    let revision = version(sources.first().context("diary source missing")?);
    let insert = "INSERT INTO diary_sources VALUES(?1,?2)";
    db.execute(insert, params![original.id, revision])?;
    drop(db);
    assert!(candidate_needs_rebuild(&store, generation)?);
    let stale = json!({"source": "stale", "count": 0, "ids_digest": digest("")});
    let manifest = json!({"sources": {"original": stale}});
    store.meta_set(&manifest_key(generation), &manifest.to_string())?;
    assert!(candidate_needs_rebuild(&store, generation)?);

    let other = LocalStore::open_existing(&library)?;
    let mut ordinary = source("ordinary", "unrelated memory written during preparation")?;
    ordinary.importance = "important".to_owned();
    let mut prepared_count = 0;
    let mut prepare = |entry: &MemoryEntry| {
        if prepared_count == 0 {
            put(&other, &keys, &ordinary)?;
        }
        prepared_count += 1;
        raw_artifact(isolate.path(), provider.prepare(entry)?)
    };
    let interrupted = rebuild_candidate_with_progress(
        &store,
        generation,
        task_id,
        || Ok(()),
        open,
        &mut prepare,
        |action| action(),
        |done, total| {
            assert_eq!(total, None);
            assert_eq!(opened.get(), done);
            anyhow::ensure!(done < 1, "fixture interrupted after a checkpoint");
            Ok(())
        },
    );
    assert!(format!("{}", interrupted.unwrap_err()).contains("fixture interrupted"));
    assert_eq!(opened.replace(0), 1);
    assert!(candidate_needs_rebuild(&store, generation)?);
    let mut progress = Vec::new();
    rebuild_candidate_with_progress(
        &store,
        generation,
        task_id,
        || Ok(()),
        open,
        &mut prepare,
        |action| action(),
        |done, total| {
            progress.push((done, total));
            Ok(())
        },
    )?;
    assert_eq!(progress, [(0, None), (1, None), (2, None), (2, Some(2))]);
    assert_eq!(opened.replace(0), 1);
    assert!(!candidate_needs_rebuild(&store, generation)?);
    progress.clear();
    rebuild_candidate_with_progress(
        &store,
        generation,
        task_id,
        || Ok(()),
        open,
        |_| anyhow::bail!("already cached"),
        |action| action(),
        |done, total| {
            progress.push((done, total));
            Ok(())
        },
    )?;
    assert_eq!(progress, [(0, None), (1, None), (2, None), (2, Some(2))]);
    assert_eq!(opened.replace(0), 0);

    let added = source("added", "new diary added during catch-up")?;
    rebuild_candidate_with_progress(
        &store,
        generation,
        task_id,
        || Ok(()),
        open,
        |_| anyhow::bail!("already cached"),
        |action| action(),
        |done, _| {
            if done == 1 {
                put(&other, &keys, &added)?;
            }
            Ok(())
        },
    )?;
    assert!(candidate_needs_rebuild(&store, generation)?);
    original.content = "edited diary record".into();
    original.updated_at = "2026-10-27T09:00:01Z".into();
    put(&store, &keys, &original)?;
    rebuild_candidate_with_progress(
        &store,
        generation,
        task_id,
        || Ok(()),
        open,
        &mut prepare,
        |action| action(),
        |_, _| Ok(()),
    )?;
    assert_eq!(prepared_count, 4);
    assert!(!candidate_needs_rebuild(&store, generation)?);
    assert!(store.forget_memory_exact(&original.id)?);
    assert!(candidate_needs_rebuild(&store, generation)?);
    rebuild_candidate_with_progress(
        &store,
        generation,
        task_id,
        || Ok(()),
        open,
        |_| anyhow::bail!("already cached"),
        |action| action(),
        |_, _| Ok(()),
    )?;
    assert!(!candidate_needs_rebuild(&store, generation)?);
    let db = cache_at(&path, true)?.context("candidate cache missing")?;
    let sql = "SELECT source_id FROM diary_artifacts";
    let remaining = db.query_row(sql, [], |row| row.get::<_, String>(0))?;
    assert_eq!(remaining, added.id);
    let count = "SELECT count(*) FROM diary_artifacts";
    assert_eq!(db.query_row(count, [], |row| row.get::<_, usize>(0))?, 1);
    drop(db);
    assert!(store.forget_memory_exact(&added.id)?);
    assert!(candidate_needs_rebuild(&store, generation)?);
    rebuild_candidate_with_progress(
        &store,
        generation,
        task_id,
        || Ok(()),
        open,
        |_| anyhow::bail!("no sources"),
        |action| action(),
        |done, total| {
            assert_eq!((done, total), (0, Some(0)));
            Ok(())
        },
    )?;
    assert!(!candidate_needs_rebuild(&store, generation)?);
    store.queue_selection(&active, task_id)?;
    assert!(rebuild_candidate_with_progress(
        &store,
        &active.generation,
        task_id,
        || Ok(()),
        open,
        |_| anyhow::bail!("active"),
        |action| action(),
        |_, _| Ok(()),
    )
    .is_err());
    assert_eq!(
        store
            .meta_get(core_sdk::profiles::ACTIVE_SELECTION_KEY)?
            .as_deref(),
        Some(active_wire.as_str())
    );
    for (path, before) in incumbent_paths.iter().zip(incumbents) {
        assert_eq!(std::fs::read(path)?, before);
    }
    Ok(())
}

#[test]
fn diary_candidate_streams_progress_without_modifying_existing_caches() -> Result<()> {
    let isolate = crate::test_lock::Isolate::new()?;
    let library = isolate.path().join("diary.db");
    let store = LocalStore::open(&library)?;
    let keys = SessionKeys::from_urk([37; 32])?;
    let provider = core_sdk::search::HashingEmbedder::new(8);
    let active = selection(provider.model_name(), "fixture-incumbent")?;
    store.meta_set(
        core_sdk::profiles::ACTIVE_SELECTION_KEY,
        &serde_json::to_string(&active)?,
    )?;
    let entry = source("original", "first record\n[10:00] second record")?;
    put(&store, &keys, &entry)?;
    let stored = store.active_diary_entries(None, |_| String::new())?;
    let revision = version(stored.first().context("diary source missing")?);
    let legacy_path = library.with_file_name("diary-fragments-v1.db");
    let incumbent_path = library.with_file_name(candidate_filename(&active.generation));
    let db = writable_cache(&incumbent_path)?;
    db.execute(
        "INSERT INTO diary_sources VALUES(?1,?2)",
        params![entry.id, revision],
    )?;
    for fragment in split(&entry, &revision) {
        db.execute(
            "INSERT INTO diary_artifacts VALUES(?1,?2,?3,x'01')",
            params![fragment.index_id, entry.id, active.generation],
        )?;
    }
    drop(db);
    let incumbent_bytes = std::fs::read(&incumbent_path)?;
    let run = |generation, expected_opens| -> Result<Vec<_>> {
        let task_id = "fixture-switch";
        store.queue_selection(&selection("candidate", generation)?, task_id)?;
        let mut opened = 0;
        let mut progress = Vec::new();
        rebuild_candidate_with_progress(
            &store,
            generation,
            task_id,
            || Ok(()),
            |row| {
                opened += 1;
                store.index_input(row, |row| MemoryEngine::open(&keys, row))
            },
            |entry| raw_artifact(isolate.path(), provider.prepare(entry)?),
            |action| action(),
            |done, total| {
                progress.push((done, total));
                Ok(())
            },
        )?;
        assert_eq!(opened, expected_opens);
        Ok(progress)
    };
    let streaming = [(0, None), (1, None), (2, None), (2, Some(2))];
    assert_eq!(run("fixture-candidate", 1)?, streaming);
    assert_eq!(std::fs::read(&incumbent_path)?, incumbent_bytes);
    std::fs::rename(&incumbent_path, &legacy_path)?;
    std::fs::write(&incumbent_path, b"invalid SQLite cache")?;
    let legacy_bytes = std::fs::read(&legacy_path)?;
    assert_eq!(run("fixture-legacy", 1)?, streaming);
    assert_eq!(std::fs::read(&legacy_path)?, legacy_bytes);
    put(&store, &keys, &source("unindexed", "one more record")?)?;
    assert_eq!(
        run("fixture-legacy", 1)?,
        [(0, None), (1, None), (2, None), (3, None), (3, Some(3))]
    );
    assert_eq!(std::fs::read(&legacy_path)?, legacy_bytes);
    assert_eq!(std::fs::read(&incumbent_path)?, b"invalid SQLite cache");
    store.meta_set(&manifest_key("fixture-legacy"), r#"{"sources":{}}"#)?;
    assert!(candidate_needs_rebuild(&store, "fixture-legacy")?);
    store.meta_set(
        core_sdk::profiles::ACTIVE_SELECTION_KEY,
        &serde_json::to_string(&selection(provider.model_name(), "fixture-legacy")?)?,
    )?;
    assert!(!candidate_needs_rebuild(&store, "fixture-legacy")?);
    Ok(())
}
#[test]
fn diary_candidate_cancels_before_hashing_remaining_sources() -> Result<()> {
    let isolate = crate::test_lock::Isolate::new()?;
    let store = LocalStore::open(&isolate.path().join("diary.db"))?;
    let keys = SessionKeys::from_urk([37; 32])?;
    let provider = core_sdk::search::HashingEmbedder::new(8);
    let generation = "fixture-candidate";
    let task_id = "fixture-switch";
    store.queue_selection(&selection("candidate", generation)?, task_id)?;
    for id in ["diary-a", "diary-b", "diary-c"] {
        put(&store, &keys, &source(id, "one fragment")?)?;
    }

    for stop_after in [0, 1] {
        take_rebuild_work_counts();
        let decoded = Cell::new(0);
        let completed = Cell::new(0);
        let mut updates = Vec::new();
        let result = rebuild_candidate_with_progress(
            &store,
            generation,
            task_id,
            || {
                anyhow::ensure!(
                    stop_after == 0 || completed.get() < stop_after,
                    "cancel before next source"
                );
                Ok(())
            },
            |row| {
                let entry = store.index_input(row, |row| MemoryEngine::open(&keys, row))?;
                decoded.set(decoded.get() + 1);
                Ok(entry)
            },
            |entry| raw_artifact(isolate.path(), provider.prepare(entry)?),
            |action| action(),
            |done, total| {
                if updates.is_empty() {
                    assert_eq!((done, total), (0, None));
                    assert_eq!(take_rebuild_work_counts().0, 0);
                    assert_eq!(decoded.get(), 0);
                }
                completed.set(done);
                updates.push((done, total));
                anyhow::ensure!(stop_after != 0, "cancel at startup");
                Ok(())
            },
        );
        let expected = if stop_after == 0 {
            "cancel at startup"
        } else {
            "cancel before next source"
        };
        assert_eq!(result.unwrap_err().root_cause().to_string(), expected);
        assert_eq!(take_rebuild_work_counts().0, stop_after);
        assert_eq!(decoded.get(), stop_after);
        assert_eq!(
            updates,
            (0..=stop_after)
                .map(|done| (done, None))
                .collect::<Vec<_>>()
        );
    }
    Ok(())
}

#[test]
fn diary_candidate_stops_at_rejected_commit() -> Result<()> {
    let isolate = crate::test_lock::Isolate::new()?;
    let library = isolate.path().join("diary.db");
    let store = LocalStore::open(&library)?;
    let keys = SessionKeys::from_urk([37; 32])?;
    let provider = core_sdk::search::HashingEmbedder::new(8);
    let generation = "fixture-candidate";
    let task_id = "fixture-switch";
    store.queue_selection(&selection("candidate", generation)?, task_id)?;
    let entry = source(
        "original",
        "first diary record\n[10:00] second diary record",
    )?;
    put(&store, &keys, &entry)?;
    let mut commits = 0;
    let mut progress = Vec::new();
    let result = rebuild_candidate_with_progress(
        &store,
        generation,
        task_id,
        || Ok(()),
        |row| store.index_input(row, |row| MemoryEngine::open(&keys, row)),
        |entry| raw_artifact(isolate.path(), provider.prepare(entry)?),
        |action| {
            commits += 1;
            anyhow::ensure!(commits < 3, "fixture cancelled before the second fragment");
            action()
        },
        |done, total| {
            progress.push((done, total));
            Ok(())
        },
    );
    assert_eq!(
        result.unwrap_err().to_string(),
        "fixture cancelled before the second fragment"
    );
    assert_eq!(progress, [(0, None), (1, None)]);
    let db = cache_at(
        &library.with_file_name(candidate_filename(generation)),
        true,
    )?
    .context("candidate cache missing")?;
    let ids = db
        .prepare("SELECT id FROM diary_artifacts")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let stored = store.active_diary_entries(None, |_| String::new())?;
    let fragments = split(
        &entry,
        &version(stored.first().context("diary source missing")?),
    );
    assert_eq!(fragments.len(), 2);
    assert_eq!(ids, [fragments[0].index_id.clone()]);
    assert!(candidate_needs_rebuild(&store, generation)?);
    Ok(())
}

#[test]
fn diary_candidate_skips_committed_sources_checks_cancellation_and_repairs_corruption() -> Result<()>
{
    let isolate = crate::test_lock::Isolate::new()?;
    let store = LocalStore::open(&isolate.path().join("diary.db"))?;
    let keys = SessionKeys::from_urk([37; 32])?;
    let provider = core_sdk::search::HashingEmbedder::new(8);
    let (generation, task_id) = ("fixture-candidate", "fixture-switch");
    store.queue_selection(&selection("candidate", generation)?, task_id)?;
    put(&store, &keys, &source("diary-a", "one fragment")?)?;
    put(&store, &keys, &source("diary-b", "first\n[10:00] second")?)?;
    let rebuild = |stop_after| {
        let completed = Cell::new(0);
        let (mut opened, mut commits) = (0, 0);
        let mut prepared = Vec::new();
        let result = rebuild_candidate_with_progress(
            &store,
            generation,
            task_id,
            || {
                anyhow::ensure!(stop_after != Some(completed.get()), "cancel committed scan");
                Ok(())
            },
            |row| {
                opened += 1;
                store.index_input(row, |row| MemoryEngine::open(&keys, row))
            },
            |entry| {
                prepared.push(entry.id.clone());
                provider.prepare(entry)
            },
            |action| {
                commits += 1;
                action()
            },
            |done, _| {
                completed.set(done);
                Ok(())
            },
        );
        (result, opened, commits, prepared)
    };
    rebuild(None).0?;
    for (stop_after, expected_sources) in [(Some(0), 0), (Some(1), 1), (None, 2)] {
        take_rebuild_work_counts();
        let (result, opened, commits, prepared) = rebuild(stop_after);
        if stop_after.is_some() {
            assert_eq!(result.unwrap_err().to_string(), "cancel committed scan");
        } else {
            result?;
        }
        assert_eq!(take_rebuild_work_counts().0, expected_sources);
        assert_eq!(opened, 0);
        assert!(prepared.is_empty());
        assert_eq!(commits, 1, "only cache initialization needs a checkpoint");
    }
    let db = writable_cache(&candidate_cache_path(generation)?)?;
    let ids = db
        .prepare("SELECT id FROM diary_artifacts WHERE source_id='diary-b' ORDER BY id")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let [first, second] = ids.as_slice() else {
        anyhow::bail!("fixture must contain exactly two fragments");
    };
    let repair = |expected: &[&String]| -> Result<()> {
        assert!(candidate_needs_rebuild(&store, generation)?);
        let (result, _, _, mut prepared) = rebuild(None);
        result?;
        prepared.sort();
        let expected = expected.iter().map(|id| format!("diary-fragment:{id}"));
        assert_eq!(prepared, expected.collect::<Vec<_>>());
        assert!(!candidate_needs_rebuild(&store, generation)?);
        Ok(())
    };
    store.meta_set(&manifest_key(generation), "{bad")?;
    repair(&[])?;
    db.execute("DELETE FROM diary_artifacts WHERE id=?1", [first])?;
    repair(&[first])?;
    db.execute("DELETE FROM diary_artifacts WHERE source_id='diary-b'", [])?;
    repair(&[first, second])?;
    let query = "SELECT artifact FROM diary_artifacts WHERE id=?1";
    let locator: Vec<u8> = db.query_row(query, [first], |row| row.get(0))?;
    let identity = locator
        .strip_prefix(b"rsi1:")
        .context("fixture locator missing")?;
    let identity = std::str::from_utf8(identity)?;
    let path = isolate.path().join("core-index").join(identity);
    let mut bytes = std::fs::read(&path)?;
    let decoder = flate2::read::ZlibDecoder::new(bytes.as_slice());
    let mut artifact: serde_json::Value = serde_json::from_reader(decoder)?;
    artifact["revision"] = json!("old-revision");
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    serde_json::to_writer(&mut encoder, &artifact)?;
    let update = "UPDATE diary_artifacts SET artifact=?1 WHERE id=?2";
    for blob in [b"".as_slice(), b"\x01", encoder.finish()?.as_slice()] {
        db.execute(update, params![blob, first])?;
        repair(&[first])?;
    }
    *bytes.first_mut().context("fixture artifact is empty")? ^= 1;
    std::fs::write(&path, bytes)?;
    repair(&[first])?;
    std::fs::remove_file(&path)?;
    std::fs::create_dir(&path)?;
    assert!(candidate_needs_rebuild(&store, generation).is_err());
    let (result, _, _, prepared) = rebuild(None);
    let error = result.unwrap_err();
    assert!(error.to_string().contains("local index is unavailable"));
    assert!(prepared.is_empty());
    Ok(())
}

#[test]
fn diary_search_and_readiness_accept_locators_and_raw_core_artifacts() -> Result<()> {
    let isolate = crate::test_lock::Isolate::new()?;
    let store = LocalStore::open(&isolate.path().join("diary.db"))?;
    let keys = SessionKeys::from_urk([37; 32])?;
    let provider = core_sdk::search::HashingEmbedder::new(8);
    let generation = core_sdk::generation_key(provider.model_name())?;
    let active = selection(provider.model_name(), &generation)?;
    store.meta_set(
        core_sdk::profiles::ACTIVE_SELECTION_KEY,
        &serde_json::to_string(&active)?,
    )?;
    put(
        &store,
        &keys,
        &source("fixture", "searchable diary keyword")?,
    )?;
    rebuild(&store, &keys, &provider, || Ok(()), |action| action())?;
    let check = || -> Result<()> {
        assert!(!needs_rebuild(&store)?);
        let result = search(&store, &keys, "keyword", 5, 4000, true)?;
        assert!(result.semantic_ready);
        assert_eq!(result.pending_fragments, 0);
        assert_eq!(result.items.len(), 1);
        Ok(())
    };
    check()?;
    let db = writable_cache(&cache_path())?;
    let locator = db.query_row("SELECT artifact FROM diary_artifacts", [], |row| row.get(0))?;
    let prepared = raw_artifact(isolate.path(), core_sdk::Prepared { artifact: locator })?;
    db.execute(
        "UPDATE diary_artifacts SET artifact=?1",
        [&prepared.artifact],
    )?;
    drop(db);
    check()
}
