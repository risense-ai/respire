/// Remove obsolete derived rows after the final diary is removed/promoted,
/// without preparing or downloading an otherwise unused model.
pub fn clear_if_empty(
    store: &LocalStore,
    mut commit: impl FnMut(&mut dyn FnMut() -> Result<()>) -> Result<()>,
) -> Result<bool> {
    let revision = store
        .meta_get("memory_revision_v1")?
        .context("memory snapshot token unavailable")?;
    if !diaries(store)?.is_empty() {
        return Ok(false);
    }
    let path = model_cache_path(&store.retrieval_model()?)?;
    guarded(store, &revision, &mut commit, || {
        let mut db = writable_cache(&path)?;
        let tx = db.transaction()?;
        tx.execute("DELETE FROM diary_artifacts", [])?;
        tx.execute("DELETE FROM diary_sources", [])?;
        tx.commit()?;
        Ok(())
    })?;
    Ok(true)
}

/// Core preparation stays outside locks. Every durable cache mutation must be
/// executed exactly once by the runtime's short context/cancellation commit guard.
pub fn rebuild<E: Embedder>(
    store: &LocalStore,
    keys: &SessionKeys,
    provider: &E,
    check: impl FnMut() -> Result<()>,
    commit: impl FnMut(&mut dyn FnMut() -> Result<()>) -> Result<()>,
) -> Result<()> {
    rebuild_with_progress(store, keys, provider, check, commit, |_, _| Ok(()))
}

/// Incremental background rebuild: skips decryption, full-file artifact hashing, and redundant
/// write transactions for historical diary sources whose recorded version and generation match.
pub fn rebuild_incremental_with_progress<E: Embedder>(
    store: &LocalStore,
    keys: &SessionKeys,
    provider: &E,
    check: impl FnMut() -> Result<()>,
    commit: impl FnMut(&mut dyn FnMut() -> Result<()>) -> Result<()>,
    mut progress: impl FnMut(usize) -> Result<()>,
) -> Result<()> {
    rebuild_inner(
        store,
        keys,
        provider,
        check,
        commit,
        |done, _| progress(done),
        false,
    )
}

/// Report completed and optional planned fragment counts without pre-decrypting diaries.
/// When cached metadata covers all sources, `total` is `Some(count)` from the start;
/// otherwise streaming reports `None` and emits `Some(completed)` at completion.
pub fn rebuild_with_progress<E: Embedder>(
    store: &LocalStore,
    keys: &SessionKeys,
    provider: &E,
    check: impl FnMut() -> Result<()>,
    commit: impl FnMut(&mut dyn FnMut() -> Result<()>) -> Result<()>,
    progress: impl FnMut(usize, Option<usize>) -> Result<()>,
) -> Result<()> {
    rebuild_inner(store, keys, provider, check, commit, progress, true)
}

fn incumbent_cache_paths(
    store: &LocalStore,
    current_path: &std::path::Path,
) -> Vec<std::path::PathBuf> {
    let mut paths = Vec::new();
    if let Ok(Some(active)) = store.active_selection() {
        if !active.generation.is_empty() {
            let candidate =
                current_path.with_file_name(candidate::candidate_filename(&active.generation));
            if candidate != current_path {
                paths.push(candidate);
            }
        }
    }
    let legacy = current_path.with_file_name("diary-fragments-v1.db");
    if legacy != current_path && !paths.iter().any(|path| path == &legacy) {
        paths.push(legacy);
    }
    paths
}

fn db_source_fragment_counts(
    db: &Connection,
    expected_generation: Option<&str>,
) -> Result<HashMap<String, (String, usize)>> {
    let recorded_sources: HashMap<String, String> = {
        let mut stmt = db.prepare("SELECT id,source FROM diary_sources")?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<HashMap<_, _>>>()?;
        rows
    };
    let mut stats: HashMap<String, (Option<String>, usize, bool)> = HashMap::new();
    {
        let mut stmt =
            db.prepare("SELECT source_id,generation,length(artifact) FROM diary_artifacts")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?;
        for row in rows {
            let (source_id, row_gen, len) = row?;
            let entry = stats.entry(source_id).or_insert((None, 0, false));
            let gen_ok = match (expected_generation, &entry.0) {
                (Some(expected), _) => row_gen == expected,
                (None, None) => {
                    entry.0 = Some(row_gen);
                    true
                }
                (None, Some(seen)) => seen == &row_gen,
            };
            if gen_ok && len > 0 {
                entry.1 += 1;
            } else {
                entry.2 = true;
            }
        }
    }
    let mut known = HashMap::with_capacity(recorded_sources.len());
    for (id, source_version) in recorded_sources {
        let (_, count, invalid) = stats.remove(&id).unwrap_or((None, 0, false));
        if !invalid {
            known.insert(id, (source_version, count));
        }
    }
    Ok(known)
}

fn known_fragment_total_from_maps(
    store: &LocalStore,
    current_path: &std::path::Path,
    sources: &[StoredMemory],
    recorded_sources: &HashMap<String, String>,
    artifact_stats: &HashMap<String, (usize, bool)>,
) -> Option<usize> {
    if sources.is_empty() {
        return Some(0);
    }
    let mut sum = 0usize;
    let mut missing: Vec<(&str, String)> = Vec::new();
    for source in sources {
        let current_version = version(source);
        let unchanged = recorded_sources.get(&source.id).map(String::as_str)
            == Some(current_version.as_str());
        let (cached_count, has_invalid) = artifact_stats
            .get(&source.id)
            .copied()
            .unwrap_or((0, false));
        if unchanged && !has_invalid {
            sum += cached_count;
        } else {
            missing.push((source.id.as_str(), current_version));
        }
    }
    if missing.is_empty() {
        return Some(sum);
    }
    for hint_path in incumbent_cache_paths(store, current_path) {
        let Some(hint_db) = cache_at(&hint_path, true).ok().flatten() else {
            continue;
        };
        let Ok(hint_counts) = db_source_fragment_counts(&hint_db, None) else {
            continue;
        };
        missing.retain(|(id, expected_version)| {
            match hint_counts.get(*id) {
                Some((recorded_version, count)) if recorded_version == expected_version => {
                    sum += *count;
                    false
                }
                _ => true,
            }
        });
        if missing.is_empty() {
            return Some(sum);
        }
    }
    None
}

fn known_fragment_total(
    store: &LocalStore,
    db: &Connection,
    current_path: &std::path::Path,
    generation: &str,
    sources: &[StoredMemory],
) -> Result<Option<usize>> {
    if sources.is_empty() {
        return Ok(Some(0));
    }
    let current_counts = db_source_fragment_counts(db, Some(generation))?;
    let mut recorded_sources = HashMap::with_capacity(current_counts.len());
    let mut artifact_stats = HashMap::with_capacity(current_counts.len());
    for (id, (source_version, count)) in current_counts {
        recorded_sources.insert(id.clone(), source_version);
        artifact_stats.insert(id, (count, false));
    }
    Ok(known_fragment_total_from_maps(
        store,
        current_path,
        sources,
        &recorded_sources,
        &artifact_stats,
    ))
}

fn rebuild_inner<E: Embedder>(
    store: &LocalStore,
    keys: &SessionKeys,
    provider: &E,
    mut check: impl FnMut() -> Result<()>,
    mut commit: impl FnMut(&mut dyn FnMut() -> Result<()>) -> Result<()>,
    mut progress: impl FnMut(usize, Option<usize>) -> Result<()>,
    verify_unchanged: bool,
) -> Result<()> {
    let revision = store
        .meta_get("memory_revision_v1")?
        .context("memory snapshot token unavailable")?;
    let sources = diaries(store)?;
    let path = model_cache_path(provider.model_name())?;
    let mut db = None;
    check()?;
    guarded(store, &revision, &mut commit, || {
        db = Some(writable_cache(&path)?);
        Ok(())
    })?;
    let mut db = db.context("diary commit guard did not initialize cache")?;
    let generation = core_sdk::generation_key(provider.model_name())?;
    let recorded_sources: HashMap<String, String> = {
        let mut stmt = db.prepare("SELECT id,source FROM diary_sources")?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<HashMap<_, _>>>()?;
        rows
    };
    let artifact_stats: HashMap<String, (usize, bool)> = {
        let mut stmt = db.prepare("SELECT source_id,generation,length(artifact) FROM diary_artifacts")?;
        let mut stats: HashMap<String, (usize, bool)> = HashMap::new();
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?;
        for row in rows {
            let (source_id, row_gen, len) = row?;
            let entry = stats.entry(source_id).or_insert((0, false));
            if row_gen == generation && len > 0 {
                entry.0 += 1;
            } else {
                entry.1 = true;
            }
        }
        stats
    };
    let mut total = if verify_unchanged {
        known_fragment_total_from_maps(store, &path, &sources, &recorded_sources, &artifact_stats)
    } else {
        None
    };
    let mut completed = 0;
    progress(completed, total)?;
    let mut live_sources = HashSet::new();
    for source in sources {
        check()?;
        live_sources.insert(source.id.clone());
        let current_version = version(&source);
        let source_unchanged =
            recorded_sources.get(&source.id).map(String::as_str) == Some(current_version.as_str());
        let (cached_count, has_invalid) = artifact_stats
            .get(&source.id)
            .copied()
            .unwrap_or((0, false));
        if !verify_unchanged && source_unchanged && !has_invalid {
            for _ in 0..cached_count {
                check()?;
                completed += 1;
                progress(completed, total)?;
            }
            continue;
        }
        let entry = MemoryEngine::open(keys, &source)
            .with_context(|| format!("cannot decode diary {}", source.id))?;
        let cached = {
            let mut stmt = db.prepare(
                "SELECT id,artifact FROM diary_artifacts WHERE source_id=?1 AND generation=?2",
            )?;
            let rows = stmt
                .query_map(params![source.id, generation], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
                })?
                .collect::<rusqlite::Result<HashMap<_, _>>>()?;
            rows
        };
        let ready = cached.is_empty()
            || core_sdk::index_ready(&cached.values().cloned().collect::<Vec<_>>())
                .unwrap_or(false);
        let mut live = HashSet::new();
        for fragment in split(&entry, &current_version) {
            check()?;
            live.insert(fragment.index_id.clone());
            if !(ready && cached.contains_key(&fragment.index_id)) {
                let prepared = provider.prepare(&indexed_entry(&entry, &fragment))?;
                guarded(store, &revision, &mut commit, || {
                    db.execute("INSERT OR REPLACE INTO diary_artifacts(id,source_id,generation,artifact) VALUES(?1,?2,?3,?4)",params![fragment.index_id,source.id,generation,prepared.artifact])?;
                    Ok(())
                })?;
            }
            completed += 1;
            if total.is_some_and(|planned| completed > planned) {
                total = None;
            }
            progress(completed, total)?;
        }
        check()?;
        guarded(store, &revision, &mut commit, || {
            let tx = db.transaction()?;
            let ids = {
                let mut stmt = tx.prepare("SELECT id FROM diary_artifacts WHERE source_id=?1")?;
                let rows = stmt
                    .query_map([&source.id], |r| r.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                rows
            };
            for stale in ids {
                if !live.contains(&stale) {
                    tx.execute("DELETE FROM diary_artifacts WHERE id=?1", [stale])?;
                }
            }
            tx.execute(
                "INSERT OR REPLACE INTO diary_sources(id,source) VALUES(?1,?2)",
                params![source.id, current_version],
            )?;
            tx.commit()?;
            Ok(())
        })?;
    }
    if verify_unchanged && total != Some(completed) {
        progress(completed, Some(completed))?;
    }
    check()?;
    let stale_ids: Vec<String> = {
        let mut stmt = db.prepare(
            "SELECT id FROM diary_sources UNION SELECT source_id FROM diary_artifacts",
        )?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .filter(|id| !live_sources.contains(id))
            .collect()
    };
    if stale_ids.is_empty() {
        return Ok(());
    }
    guarded(store, &revision, &mut commit, || {
        let tx = db.transaction()?;
        for id in &stale_ids {
            tx.execute("DELETE FROM diary_artifacts WHERE source_id=?1", [id])?;
            tx.execute("DELETE FROM diary_sources WHERE id=?1", [id])?;
        }
        tx.commit()?;
        Ok(())
    })
}
fn guarded(
    store: &LocalStore,
    revision: &str,
    commit: &mut impl FnMut(&mut dyn FnMut() -> Result<()>) -> Result<()>,
    action: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let mut action = Some(action);
    commit(&mut || {
        let action = action
            .take()
            .context("diary commit executed more than once")?;
        // Existing SQLite writer reservation serializes source changes with the
        // derived commit. O(1) revision check replaces per-source full-catalog reads.
        store.write_transaction(|| {
            anyhow::ensure!(
                store.meta_get("memory_revision_v1")?.as_deref() == Some(revision),
                "diary source changed while indexing; retry"
            );
            action()
        })
    })?;
    anyhow::ensure!(
        action.is_none(),
        "diary commit guard did not execute its action"
    );
    Ok(())
}

fn budget(
    mut matches: Vec<Fragment>,
    limit: usize,
    max_chars: usize,
    ready: bool,
    pending: usize,
) -> Result<FragmentResult> {
    anyhow::ensure!((1..=LIMIT_MAX).contains(&limit), "limit must be 1..=20");
    anyhow::ensure!(
        (512..=BUDGET_MAX).contains(&max_chars),
        "max-chars must be 512..=12000 (Unicode characters, not tokens)"
    );
    let mut out = FragmentResult {
        items: Vec::new(),
        semantic_ready: ready,
        pending_fragments: pending,
        truncated: matches.len() > limit,
        max_chars,
        offset_unit: "unicode_scalar",
    };
    matches.truncate(limit);
    for mut hit in matches {
        let used = serde_json::to_string(&out)?.chars().count();
        let overhead = {
            let mut empty = hit.clone();
            empty.text.clear();
            serde_json::to_string(&empty)?.chars().count() + 2
        };
        if used + overhead >= max_chars {
            out.truncated = true;
            break;
        }
        let remaining = max_chars - used - overhead;
        if hit.text.chars().count() > remaining {
            let window = hit.anchor.saturating_sub(remaining / 3);
            hit.text = hit.text.chars().skip(window).take(remaining).collect();
            hit.start += window;
            hit.end = hit.start + hit.text.chars().count();
            hit.truncated = true;
            out.truncated = true;
        }
        // JSON escaping can require more space than the raw text.
        out.items.push(hit);
        while serde_json::to_string(&out)?.chars().count() > max_chars {
            let last = out.items.last_mut().context("missing diary result item")?;
            if last.text.pop().is_none() {
                out.items.pop();
                break;
            }
            last.end = last.start + last.text.chars().count();
            last.truncated = true;
            out.truncated = true;
        }
    }
    Ok(out)
}

