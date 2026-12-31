use super::*;
use serde::Deserialize;
use std::path::PathBuf;

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct CandidateManifest {
    sources: HashMap<String, SourceManifest>,
}

#[derive(Deserialize, PartialEq, Serialize)]
struct SourceManifest {
    source: String,
    count: usize,
    ids_digest: String,
}

fn manifest_key(generation: &str) -> String {
    format!("diary_candidate_manifest_v1:{}", digest(generation))
}

fn read_manifest(store: &LocalStore, key: &str) -> Result<Option<CandidateManifest>> {
    Ok(store
        .meta_get(key)?
        .and_then(|value| serde_json::from_str(&value).ok()))
}

fn ids_digest<'a>(ids: impl IntoIterator<Item = &'a String>) -> String {
    let mut ids = ids.into_iter().map(String::as_str).collect::<Vec<_>>();
    ids.sort_unstable();
    digest(&ids.join("\n"))
}

fn is_corrupt_artifact_error(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        let message = cause.to_string();
        [
            "invalid Core artifact",
            "unsupported Core artifact version",
            "unsupported Core artifact revision",
            "invalid index artifact encoding",
            "invalid local index locator",
            "local index is corrupt",
        ]
        .iter()
        .any(|pattern| message.contains(*pattern))
    })
}

fn artifacts_ready(artifacts: &[Vec<u8>]) -> Result<bool> {
    match core_sdk::index_ready(artifacts) {
        Err(error) if is_corrupt_artifact_error(&error) => Ok(false),
        result => result,
    }
}

fn active_generation(store: &LocalStore) -> Result<String> {
    match store.active_selection()? {
        Some(active) if !active.generation.is_empty() => Ok(active.generation),
        _ => store.active_generation_key(),
    }
}

pub fn candidate_cache_path(generation: &str) -> Result<PathBuf> {
    Ok(cache_path().with_file_name(candidate_filename(generation)))
}

pub(super) fn candidate_filename(generation: &str) -> String {
    format!("diary-fragments-{}.db", digest(generation))
}

pub fn candidate_needs_rebuild(store: &LocalStore, generation: &str) -> Result<bool> {
    let path = store
        .backup_target()?
        .with_file_name(candidate_filename(generation));
    let mut sources = store.diary_index_entries()?;
    let Some(db) = cache_at(&path, true)? else {
        return Ok(!sources.is_empty());
    };
    // Background indexing owns the active cache and does not update candidate checkpoints.
    if active_generation(store)? == generation {
        return cache_needs_rebuild_mode(&db, sources, || Ok(generation.to_owned()), true);
    }
    if sources.is_empty() {
        let has_rows = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM diary_sources) OR EXISTS(SELECT 1 FROM diary_artifacts)",
            [],
            |row| row.get(0),
        )?;
        return Ok(has_rows);
    }
    let Some(manifest) = read_manifest(store, &manifest_key(generation))? else {
        return Ok(true);
    };
    let tx = db.unchecked_transaction()?;
    let recorded = {
        let mut statement = tx.prepare("SELECT id,source FROM diary_sources")?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        rows.collect::<rusqlite::Result<HashMap<_, _>>>()?
    };
    if manifest.sources.len() != sources.len() || recorded.len() != sources.len() {
        return Ok(true);
    }
    for (source, token) in &mut sources {
        let current = token.take().unwrap_or_else(|| version(source));
        if recorded.get(&source.id) != Some(&current)
            || manifest.sources.get(&source.id).is_none_or(|expected| expected.source != current)
        {
            return Ok(true);
        }
    }
    let mut artifacts_by_source = {
        let mut statement =
            tx.prepare("SELECT source_id,id,generation,artifact FROM diary_artifacts")?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Vec<u8>>(3)?,
            ))
        })?;
        let mut artifacts = HashMap::<_, Vec<_>>::new();
        for row in rows {
            let (source_id, id, key, artifact) = row?;
            artifacts
                .entry(source_id)
                .or_default()
                .push((id, key, artifact));
        }
        artifacts
    };
    tx.commit()?;
    if !artifacts_by_source
        .keys()
        .all(|id| recorded.contains_key(id))
    {
        return Ok(true);
    }
    let mut all_artifacts = Vec::new();
    for (source, _) in &sources {
        let expected = &manifest.sources[&source.id];
        let artifacts = artifacts_by_source.remove(&source.id).unwrap_or_default();
        if expected.count != artifacts.len()
            || expected.ids_digest != ids_digest(artifacts.iter().map(|(id, _, _)| id))
            || artifacts
                .iter()
                .any(|(_, key, artifact)| key != generation || artifact.is_empty())
        {
            return Ok(true);
        }
        all_artifacts.extend(artifacts.into_iter().map(|(_, _, artifact)| artifact));
    }
    if all_artifacts.is_empty() {
        return Ok(false);
    }
    Ok(!artifacts_ready(&all_artifacts)?)
}

/// Progress counts checked fragments, including ready checkpoints, and reports a total when known.
pub fn rebuild_candidate_with_progress(
    store: &LocalStore,
    generation: &str,
    task_id: &str,
    mut check: impl FnMut() -> Result<()>,
    mut open_entry: impl FnMut(&StoredMemory) -> Result<(MemoryEntry, Option<String>)>,
    mut prepare_entry: impl FnMut(&MemoryEntry) -> Result<core_sdk::Prepared>,
    mut commit: impl FnMut(&mut dyn FnMut() -> Result<()>) -> Result<()>,
    mut progress: impl FnMut(usize, Option<usize>) -> Result<()>,
) -> Result<()> {
    anyhow::ensure!(
        !generation.is_empty(),
        "candidate diary generation is missing"
    );
    let path = store
        .backup_target()?
        .with_file_name(candidate_filename(generation));
    let sources = store.diary_index_entries()?;
    let mut commit_checkpoint = |action: &mut dyn FnMut() -> Result<()>| {
        commit(&mut || checkpoint(store, task_id, generation, &mut *action))
    };
    let mut db = None;
    commit_checkpoint(&mut || {
        db = Some(writable_cache(&path)?);
        Ok(())
    })?;
    let mut db = db.context("candidate diary cache was not opened")?;
    let manifest_key = manifest_key(generation);
    let mut manifest = read_manifest(store, &manifest_key)?.unwrap_or_default();
    let initial_total = sources.is_empty().then_some(0);
    progress(0, initial_total)?;
    let mut completed = 0;
    let mut live_sources = HashSet::new();
    for (source, revision_token) in sources {
        check()?;
        live_sources.insert(source.id.clone());
        let recorded: Option<String> = db
            .query_row(
                "SELECT source FROM diary_sources WHERE id=?1",
                [&source.id],
                |row| row.get(0),
            )
            .optional()?;
        let cached = {
            let mut statement = db
                .prepare("SELECT id,generation,artifact FROM diary_artifacts WHERE source_id=?1")?;
            let rows = statement.query_map([&source.id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    (row.get::<_, String>(1)?, row.get::<_, Vec<u8>>(2)?),
                ))
            })?;
            rows.collect::<rusqlite::Result<HashMap<_, _>>>()?
        };
        let current_version = revision_token.unwrap_or_else(|| version(&source));
        if let Some(expected) = manifest.sources.get(&source.id) {
            if recorded.as_ref() == Some(&expected.source)
                && current_version == expected.source
                && expected.count == cached.len()
                && expected.ids_digest == ids_digest(cached.keys())
                && cached
                    .values()
                    .all(|(key, artifact)| key == generation && !artifact.is_empty())
                && (cached.is_empty()
                    || artifacts_ready(
                        &cached
                            .values()
                            .map(|(_, artifact)| artifact.clone())
                            .collect::<Vec<_>>(),
                    )?)
            {
                for _ in 0..expected.count {
                    check()?;
                    completed += 1;
                    progress(completed, None)?;
                }
                continue;
            }
        }
        check()?;
        let (entry, token) =
            open_entry(&source).with_context(|| format!("cannot decode diary {}", source.id))?;
        let check_source = || -> Result<()> {
            anyhow::ensure!(token.as_ref().is_none_or(|value| value == &current_version)
                && store.diary_index_source(&source.id)? == token, "diary source changed while indexing; retry");
            Ok(())
        };
        let fragments = split(&entry, &current_version);
        let mut live = HashSet::new();
        let mut changed = recorded.as_deref() != Some(current_version.as_str());
        for fragment in fragments {
            check()?;
            let fragment_ready = match cached.get(&fragment.index_id) {
                Some((key, artifact)) if key == generation && !artifact.is_empty() => {
                    artifacts_ready(std::slice::from_ref(artifact))?
                }
                _ => false,
            };
            if !fragment_ready {
                let prepared = prepare_entry(&indexed_entry(&entry, &fragment))?;
                anyhow::ensure!(
                    !prepared.artifact.is_empty(),
                    "candidate diary artifact is empty"
                );
                anyhow::ensure!(
                    core_sdk::index_ready(std::slice::from_ref(&prepared.artifact))?,
                    "candidate diary artifact is not ready"
                );
                commit_checkpoint(&mut || {
                    check_source()?;
                    db.execute(
                        "INSERT OR REPLACE INTO diary_artifacts(id,source_id,generation,artifact) VALUES(?1,?2,?3,?4)",
                        params![fragment.index_id, source.id, generation, prepared.artifact],
                    )?;
                    Ok(())
                })?;
                changed = true;
            }
            live.insert(fragment.index_id);
            completed += 1;
            progress(completed, None)?;
        }
        let stale_artifacts = cached
            .keys()
            .filter(|id| !live.contains(*id))
            .collect::<Vec<_>>();
        let expected = SourceManifest {
            source: current_version.clone(),
            count: live.len(),
            ids_digest: ids_digest(&live),
        };
        if changed
            || !stale_artifacts.is_empty()
            || manifest.sources.get(&source.id) != Some(&expected)
        {
            manifest.sources.insert(source.id.clone(), expected);
            commit_checkpoint(&mut || {
                check_source()?;
                let tx = db.transaction()?;
                for &id in &stale_artifacts {
                    tx.execute("DELETE FROM diary_artifacts WHERE id=?1", [id])?;
                }
                tx.execute(
                    "INSERT OR REPLACE INTO diary_sources(id,source) VALUES(?1,?2)",
                    params![source.id, current_version],
                )?;
                store.meta_set(&manifest_key, &serde_json::to_string(&manifest)?)?;
                tx.commit()?;
                Ok(())
            })?;
        }
    }
    check()?;
    let stale = {
        let mut statement =
            db.prepare("SELECT id FROM diary_sources UNION SELECT source_id FROM diary_artifacts")?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .filter(|id| !live_sources.contains(id))
            .collect::<Vec<_>>()
    };
    let previous_count = manifest.sources.len();
    manifest.sources.retain(|id, _| live_sources.contains(id));
    if !stale.is_empty() || manifest.sources.len() != previous_count {
        commit_checkpoint(&mut || {
            let tx = db.transaction()?;
            for id in &stale {
                tx.execute("DELETE FROM diary_artifacts WHERE source_id=?1", [id])?;
                tx.execute("DELETE FROM diary_sources WHERE id=?1", [id])?;
            }
            store.meta_set(&manifest_key, &serde_json::to_string(&manifest)?)?;
            tx.commit()?;
            Ok(())
        })?;
    }
    if initial_total != Some(completed) {
        progress(completed, Some(completed))?;
    }
    Ok(())
}

fn checkpoint(
    store: &LocalStore,
    task_id: &str,
    generation: &str,
    action: impl FnOnce() -> Result<()>,
) -> Result<()> {
    store.write_transaction(|| {
        let task: serde_json::Value = serde_json::from_str(
            &store
                .meta_get("embedding_pending_task_v1")?
                .context("model switch task missing")?,
        )?;
        anyhow::ensure!(task["id"] == task_id, "model switch task changed");
        let pending = store
            .pending_selection()?
            .context("model switch target missing")?;
        anyhow::ensure!(
            pending.generation == generation,
            "model switch target changed"
        );
        anyhow::ensure!(
            active_generation(store)? != generation,
            "candidate diary cache is active"
        );
        action()
    })
}

#[cfg(test)]
#[path = "diary_candidate_tests.rs"]
mod tests;
