use crate::model_progress;
#[cfg(not(test))]
use respire_app::core_sdk::worker::CandidateWorker;
use respire_app::{
    diary, transport::local::{ModelSwitchArtifact, RecordCandidateBatch}, MemoryEntry, StoredMemory,
};
#[cfg(not(test))]
use respire_spawn::owner_credential::ModelJobRoot;
#[cfg(test)]
mod native_fixture {
    use super::*;
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/rpc_serve/parts/shadow_switch_fixture.rs"
    ));
}
#[cfg(test)]
pub(crate) use native_fixture::{
    check_shadow_admission_fixture, legacy_model_fixture, pause_after_checkpoint, take_shadow_calls,
};
#[cfg(test)]
use native_fixture::{CandidateWorker, ModelJobRoot};

pub(crate) fn shadow_target(store: &LocalStore, target: &mut Selection) -> Result<bool> {
    if target.backend_profile.backend != "onnx" {
        return Ok(false);
    }
    target.generation = profiles::generation_key_for_profile(target)?;
    Ok(target.profile.isolate_engines || target.generation != store.active_generation_key()?)
}

pub(crate) fn switch_store_fence<T>(
    check: &impl Fn() -> Result<()>,
    action: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let gate = shared_exclusive();
    loop {
        check()?;
        let identity = SCOPE_EXECUTION
            .read()
            .map_err(|_| anyhow::anyhow!("model switch identity fence poisoned"))?;
        match gate.try_owner_foreground() {
            Ok(Some(_held)) => {
                check()?;
                return action();
            }
            Ok(None) => anyhow::bail!("model switch store fence poisoned"),
            Err(()) => {
                drop(identity);
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

pub(crate) fn pause_shadow_serving() -> Result<()> {
    ShadowServing::set(false)
}

struct ShadowServing;

impl ShadowServing {
    fn set(active: bool) -> Result<()> {
        let _admission = PROFILE_ADMISSION
            .lock()
            .map_err(|_| anyhow::anyhow!("model admission lock poisoned"))?;
        SHADOW_SERVING.store(active, Ordering::Release);
        Ok(())
    }

    fn pause_when_background_idle(check: &impl Fn() -> Result<()>) -> Result<()> {
        loop {
            check()?;
            {
                let _admission = PROFILE_ADMISSION
                    .lock()
                    .map_err(|_| anyhow::anyhow!("model admission lock poisoned"))?;
                if !CLASSIFY_RUNNING.load(Ordering::Acquire) && !sync_running() {
                    SHADOW_SERVING.store(false, Ordering::Release);
                    return Ok(());
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Drop for ShadowServing {
    fn drop(&mut self) {
        SHADOW_SERVING.store(false, Ordering::Release);
    }
}

pub(crate) fn run_shadow_switch(
    store: &LocalStore,
    task_id: &str,
    target: &Selection,
    check: impl Fn() -> Result<()>,
    decode: impl Fn(&StoredMemory) -> Result<MemoryEntry>,
    progress: impl Fn(&str, u64, Option<u64>) -> Result<()>,
    commit: impl Fn(bool, &mut dyn FnMut() -> Result<()>) -> Result<()>,
) -> Result<Value> {
    let generation = crate::rpc_worker::sync_generation();
    let _serving = ShadowServing;
    ShadowServing::set(true)?;
    let reuse_generation = store.active_generation_key()? == target.generation;
    let check = || {
        check()?;
        model_progress::switch_checkpoint(task_id, None)
    };
    let report = |phase, done, total| {
        model_progress::switch_checkpoint(task_id, Some((phase, &target.model, done, total)))?;
        progress(phase, done, total)
    };
    switch_store_fence(&check, || {
        commit(false, &mut || store.queue_selection(target, task_id))
    })?;
    let database = store.backup_target()?;
    report("switch-load", 0, None)?;
    let base = database.parent().context("model switch library missing")?;
    CandidateWorker::ensure_retired().context("previous candidate Core worker has not exited")?;
    let (root, reclaim) = crate::rpc_worker::retained_slots::scan(
        generation,
        || ModelJobRoot::claim_after_reclaim(base),
        |(_, report)| report,
    )
    .context("cannot reclaim and claim a private candidate directory")?;
    let start = || {
        let (data, index, scratch) = root.paths()?;
        CandidateWorker::start(data, &index, &scratch, target.clone())
    };
    let mut worker = match start() {
        Ok(worker) => worker,
        Err(error) => {
            let failure = Err(error).context("cannot start candidate Core worker");
            if let Err(retire) = CandidateWorker::ensure_retired() {
                let warning = format!("candidate startup cleanup failed; private directory retained: {retire:#}");
                return retained_candidate_result(generation, root.slot_name(), warning, failure);
            }
            return cleanup_candidate_root(generation, root, failure);
        }
    };
    let result = (|| {
        worker.probe(check)?;
        const BATCH: usize = 32;
        const FINAL_BATCH: usize = 16;
        let counts = || store.pending_candidate_counts(&target.generation);
        let fetch = |limit| store.fetch_pending_candidate_batch(&target.generation, limit);
        let diary_pending = || diary::candidate_needs_rebuild(store, &target.generation);
        let decode_scoped = |row: &StoredMemory| {
            let _identity = SCOPE_EXECUTION
                .read()
                .map_err(|_| anyhow::anyhow!("model switch identity fence poisoned"))?;
            check()?;
            decode(row)
        };
        for _ in 0..16 {
            let (mut indexed, mut total) = counts()?;
            report("switch-index", indexed as u64, Some(total as u64))?;
            let batches = if reuse_generation {
                0
            } else {
                total.saturating_sub(indexed).div_ceil(BATCH)
            };
            for _ in 0..batches {
                check()?;
                let rows = fetch(BATCH)?;
                if rows.is_empty() {
                    break;
                }
                let batch_base = indexed;
                let batch_total = total;
                let artifacts = prepare_batch(
                    store, target, &mut worker,
                    &rows,
                    &decode_scoped,
                    &check,
                    |offset| {
                        if batch_base == 0 && offset == 1 || offset % 4 == 0 {
                            report(
                                "switch-index",
                                (batch_base + offset).min(batch_total) as u64,
                                Some(batch_total as u64),
                            )?;
                        }
                        Ok(())
                    },
                )?;
                switch_store_fence(&check, || {
                    commit(false, &mut || {
                        checkpoint_batch(store, target, task_id, &rows, &artifacts)
                    })
                })?;
                (indexed, total) = counts()?;
                report("switch-index", indexed as u64, Some(total as u64))?;
                #[cfg(test)]
                native_fixture::after_checkpoint(&target.model, &check)?;
            }
            let (indexed, total) = counts()?;
            if total.saturating_sub(indexed) > FINAL_BATCH {
                continue;
            }
            if !reuse_generation && diary_pending()? {
                diary::rebuild_candidate_with_progress(
                    store,
                    &target.generation,
                    task_id,
                    check,
                    decode_scoped,
                    |entry| worker.prepare(entry, check),
                    |action| switch_store_fence(&check, || commit(false, action)),
                    |done, total| report("switch-diary", done as u64, total.map(|n| n as u64)),
                )?;
            }
            ShadowServing::pause_when_background_idle(&check)?;
            let deadline = Instant::now() + Duration::from_secs(2);
            while incumbent_reads_running() {
                check()?;
                if Instant::now() >= deadline {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            if !incumbent_reads_running() {
                let mut activate = || {
                    profiles::exclusive(|| {
                        check()?;
                        let (indexed, total) = counts()?;
                        if (reuse_generation && indexed != total)
                            || total.saturating_sub(indexed) > FINAL_BATCH
                            || diary_pending()?
                        {
                            return Ok(false);
                        }
                        if !reuse_generation && indexed != total {
                            let rows = fetch(FINAL_BATCH)?;
                            let artifacts = prepare_batch(
                                store, target, &mut worker,
                                &rows,
                                &decode,
                                &check,
                                |_| Ok(()),
                            )?;
                            commit(false, &mut || {
                                checkpoint_batch(store, target, task_id, &rows, &artifacts)
                            })?;
                        }
                        let (indexed, total) = counts()?;
                        anyhow::ensure!(
                            indexed == total && !diary_pending()?,
                            "candidate index is incomplete"
                        );
                        report("switch-index", indexed as u64, Some(total as u64))?;
                        worker.close()?;
                        check()?;
                        commit(true, &mut || {
                            let mut embedder = crate::engine::EMBEDDER_SLOT
                                .lock()
                                .map_err(|_| anyhow::anyhow!("embedder cache poisoned"))?;
                            if reuse_generation {
                                store.activate_selection(target, &store.memory_revision()?)?;
                            } else {
                                store.activate_shadow_selection(target, task_id)?;
                            }
                            if let Err(error) = respire_app::resident::clear() {
                                eprintln!("model switch committed; resident cache cleanup failed: {error:#}");
                            }
                            *embedder = None;
                            profiles::set_active(Some(target.clone()));
                            Ok(())
                        })?;
                        Ok(true)
                    })
                };
                let deadline = Instant::now() + Duration::from_millis(500);
                let activated = loop {
                    check()?;
                    match try_owner_store_fence(&mut activate) {
                        Err(()) if Instant::now() < deadline => {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        result => break result,
                    }
                };
                match activated {
                    Ok(Some(Ok(true))) => {
                        return Ok(
                            json!({"selection":target,"active_changed":true,"semantic":"ready",
                                "reclaim_skipped": reclaim.skipped,
                                "retained_switch_slots": crate::rpc_worker::retained_switch_slots(&reclaim.retained)}),
                        )
                    }
                    Ok(Some(Err(error))) => return Err(error),
                    Ok(None) => anyhow::bail!("model switch cutover fence unavailable"),
                    Ok(Some(Ok(false))) | Err(()) => {}
                }
            }
            ShadowServing::set(true)?;
        }
        anyhow::bail!("candidate did not catch up with the serving library; resume the switch")
    })()
    .map_err(candidate_failure);
    if result.is_err() && !worker.is_closed() {
        if let Err(error) = worker.retire() {
            let warning = format!("candidate retirement failed; private directory retained: {error:#}");
            return retained_candidate_result(generation, root.slot_name(), warning, result);
        }
    }
    cleanup_candidate_root(generation, root, result)
}

fn candidate_failure(error: anyhow::Error) -> anyhow::Error {
    // Core may attach a retirement error to a cancelled IPC call.
    if error.is::<model_progress::OperationStopped>() && error.chain().nth(1).is_some() {
        eprintln!("candidate worker stopped: {error:#}");
        return match error.downcast::<model_progress::OperationStopped>() {
            Ok(stopped) => stopped.into(),
            Err(error) => error,
        };
    }
    error
}

fn cleanup_candidate_root(
    generation: usize,
    root: ModelJobRoot,
    result: Result<Value>,
) -> Result<Value> {
    let slot = root.slot_name();
    match root.remove_empty() {
        Ok(()) => result,
        Err(error) => {
            let warning = format!("private candidate directory retained: {error}");
            retained_candidate_result(generation, slot, warning, result)
        }
    }
}

fn retained_candidate_result(
    generation: usize,
    slot: &str,
    warning: String,
    result: Result<Value>,
) -> Result<Value> {
    eprintln!("{slot}: {warning}");
    if let Err(error) = crate::rpc_worker::retained_slots::record(generation, slot, &warning) {
        eprintln!("cannot record retained model switch slot {slot}: {error}");
    }
    match result {
        Ok(mut committed) => {
            committed["cleanup_warning"] = json!(warning);
            Ok(committed)
        }
        Err(failure) if failure.is::<model_progress::OperationStopped>() => Err(failure),
        Err(failure) => Err(failure.context(warning)),
    }
}

enum CandidateBatch {
    Records(RecordCandidateBatch),
    Legacy(Vec<Vec<u8>>),
}

fn prepare_batch(
    store: &LocalStore,
    target: &Selection,
    worker: &mut CandidateWorker,
    rows: &[StoredMemory],
    decode: &impl Fn(&StoredMemory) -> Result<MemoryEntry>,
    check: &impl Fn() -> Result<()>,
    mut on_item: impl FnMut(usize) -> Result<()>,
) -> Result<CandidateBatch> {
    if store.has_structured_records()? {
        let mut done = 0;
        let batch = store.prepare_record_candidates(target, rows, |entry| {
            check()?;
            let artifact = worker.prepare(entry, check)?.artifact;
            done += 1;
            on_item(done)?;
            Ok(artifact)
        })?;
        return Ok(CandidateBatch::Records(batch));
    }
    let mut artifacts = Vec::with_capacity(rows.len());
    for (index, row) in rows.iter().enumerate() {
        check()?;
        let entry = decode(row)?;
        artifacts.push(worker.prepare(&entry, check)?.artifact);
        on_item(index + 1)?;
    }
    Ok(CandidateBatch::Legacy(artifacts))
}

fn checkpoint_batch(
    store: &LocalStore,
    target: &Selection,
    task_id: &str,
    rows: &[StoredMemory],
    artifacts: &CandidateBatch,
) -> Result<()> {
    let artifacts = match artifacts {
        CandidateBatch::Records(batch) => return store.checkpoint_record_candidates(target, task_id, batch),
        CandidateBatch::Legacy(artifacts) => artifacts,
    };
    let batch = rows
        .iter()
        .zip(artifacts)
        .map(|(row, opaque)| ModelSwitchArtifact {
            id: &row.id,
            ciphertext: &row.ciphertext,
            opaque,
        })
        .collect::<Vec<_>>();
    store.checkpoint_candidate_artifacts(target, task_id, &batch)?;
    Ok(())
}
