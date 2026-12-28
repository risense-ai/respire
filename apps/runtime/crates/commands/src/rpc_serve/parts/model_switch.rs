use respire_app::{
    auth::ModelSwitchVault,
    core_sdk::profiles::{self, Selection},
    memory::bge::BgeEmbedder,
    transport::local::LocalStore,
};

pub(crate) struct ModelSwitchReservation {
    operation: crate::model_progress::Operation,
    _admission: AdmissionGuard,
}

static SHADOW_SERVING: AtomicBool = AtomicBool::new(false);
static INCUMBENT_READS: AtomicUsize = AtomicUsize::new(0);

/// Count detached V1 recall workers until their store and model use ends.
pub(crate) struct V1RecallInFlightGuard;

impl V1RecallInFlightGuard {
    pub(crate) fn try_start() -> Result<Option<Self>> {
        let _admission = PROFILE_ADMISSION.try_lock()
            .map_err(|_| anyhow::anyhow!("model admission unavailable"))?;
        if STOPPING.load(Ordering::Acquire)
            || (model_switch_running() && !SHADOW_SERVING.load(Ordering::Acquire)) {
            return Ok(None);
        }
        INCUMBENT_READS.fetch_add(1, Ordering::AcqRel);
        RUNNING.fetch_add(1, Ordering::AcqRel);
        Ok(Some(Self))
    }
}

impl Drop for V1RecallInFlightGuard {
    fn drop(&mut self) {
        INCUMBENT_READS.fetch_sub(1, Ordering::AcqRel);
        RUNNING.fetch_sub(1, Ordering::AcqRel);
        wake_dispatcher();
    }
}

mod shadow_switch {
    use super::*;
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/rpc_serve/parts/shadow_switch.rs"));
}
pub(crate) use model_probe::ensure_switch_probed;
pub(crate) use shadow_switch::{
    pause_shadow_serving, run_shadow_switch, shadow_target, switch_store_fence,
};
#[cfg(test)]
pub(crate) use shadow_switch::{check_shadow_admission_fixture, legacy_model_fixture, pause_after_checkpoint, take_shadow_calls};

pub(crate) fn model_switch_running() -> bool {
    PROFILE_SWITCH_RUNNING.load(Ordering::Acquire)
}

impl Drop for ModelSwitchReservation {
    fn drop(&mut self) {
        SHADOW_SERVING.store(false, Ordering::Release);
        PROFILE_SWITCH_RUNNING.store(false, Ordering::Release);
    }
}

impl ModelSwitchReservation {
    /// The serving dispatcher already holds the foreground store fence.
    pub(crate) fn reserve(task_id: String) -> Result<Option<Self>> {
        Self::reserve_inner(task_id, None)
    }

    pub(crate) fn reserve_switch(task_id: String, target: &Selection) -> Result<Option<Self>> {
        Self::reserve_inner(task_id, Some(target))
    }

    fn reserve_inner(
        task_id: String,
        target: Option<&Selection>,
    ) -> Result<Option<Self>> {
        let admission = begin_admission(task_id.clone(), "model_switch")
            .context("runtime is draining and rejected new business")?;
        let _gate = PROFILE_ADMISSION
            .lock()
            .map_err(|_| anyhow::anyhow!("model admission lock poisoned"))?;
        if model_switch_running()
            || (target.is_none()
                && (incumbent_reads_running()
                    || CLASSIFY_RUNNING.load(Ordering::Acquire)
                    || WRITE_RUNNING.load(Ordering::Acquire)
                    || sync_running()))
        {
            return Ok(None);
        }
        let Some(operation) = crate::model_progress::Operation::try_reserve_task(task_id.clone())? else {
            return Ok(None);
        };
        if let Some(target) = target {
            record_switch_pending(&task_id, target);
        }
        SHADOW_SERVING.store(target.is_some(), Ordering::Release);
        PROFILE_SWITCH_RUNNING.store(true, Ordering::Release);
        Ok(Some(Self {
            operation,
            _admission: admission,
        }))
    }

    pub(crate) fn enter(&self) {
        self.operation.enter_thread();
    }
}

fn incumbent_reads_running() -> bool {
    INCUMBENT_READS.load(Ordering::Acquire) != 0
}

pub(crate) fn drain_model_switch_requests(check: &impl Fn() -> Result<()>) -> Result<()> {
    let waiting = Instant::now();
    while incumbent_reads_running() || CLASSIFY_RUNNING.load(Ordering::Acquire) || sync_running() {
        check()?;
        anyhow::ensure!(
            waiting.elapsed() < Duration::from_secs(1800),
            "model switch timed out draining in-flight requests"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
    Ok(())
}

struct IncumbentRead;

#[cfg(test)]
pub(crate) fn incumbent_read_fixture() -> impl Drop {
    IncumbentRead::start()
}

#[cfg(test)]
pub(crate) fn shadow_reads_paused_fixture() -> bool {
    model_switch_running() && !SHADOW_SERVING.load(Ordering::Acquire)
}

impl IncumbentRead {
    fn start() -> Self {
        INCUMBENT_READS.fetch_add(1, Ordering::AcqRel);
        Self
    }
}

impl Drop for IncumbentRead {
    fn drop(&mut self) {
        INCUMBENT_READS.fetch_sub(1, Ordering::AcqRel);
    }
}

pub(crate) fn run_model_switch(
    store: &LocalStore,
    vault: &ModelSwitchVault,
    task_id: &str,
    target: &mut Selection,
    check: impl Fn() -> Result<()>,
    progress: impl Fn(&str, u64, Option<u64>) -> Result<()>,
    commit: impl Fn(bool, &mut dyn FnMut() -> Result<()>) -> Result<()>,
) -> Result<Value> {
    use crate::model_progress;

    let checkpoint = || {
        check()?;
        model_progress::check()
    };
    let phase = |name| {
        store.meta_set(
            "embedding_pending_task_v1",
            &serde_json::to_string(&json!({"id": task_id, "phase": name}))?,
        )
    };
    let report = |name, model: &str, done, total| {
        model_progress::update(name, model, done, total)?;
        progress(name, done, total)
    };
    let result = (|| {
        let previous = store.active_selection()?;
        let source_revision = store
            .meta_get("memory_revision_v1")?
            .context("source revision unavailable")?;
        phase("prepare")?;
        checkpoint()?;
        report("switch-verify", &target.model, 0, None)?;
        target.validate()?;
        checkpoint()?;
        target.generation = profiles::generation_key_for_profile(target)?;
        store.meta_set(
            "embedding_pending_selection_v1",
            &serde_json::to_string(target)?,
        )?;
        profiles::exclusive(|| {
            checkpoint()?;
            let attempt = profiles::scoped(target.clone(), || {
                phase("load")?;
                report("switch-load", &target.model, 0, None)?;
                profiles::load(target)?;
                checkpoint()?;
                let embedder = BgeEmbedder::load_model(&target.model)?;
                phase("main-index")?;
                vault.build_main(store, &embedder, target, |done, total| {
                    check()?;
                    report(
                        "switch-index",
                        &target.model,
                        done as u64,
                        Some(total as u64),
                    )
                })?;
                phase("diary-index")?;
                vault.build_diary(
                    store,
                    &embedder,
                    checkpoint,
                    |action| commit(false, action),
                    |done, total| {
                        report(
                            "switch-diary",
                            &target.model,
                            done as u64,
                            total.map(|n| n as u64),
                        )
                    },
                )?;
                checkpoint()?;
                anyhow::ensure!(
                    !store.index_pending_in_generation(&target.generation)?
                        && !respire_app::diary::needs_rebuild(store)?,
                    "candidate index/source validation failed"
                );
                respire_app::resident::clear()?;
                *crate::engine::EMBEDDER_SLOT
                    .lock()
                    .map_err(|_| anyhow::anyhow!("embedder cache poisoned"))? = None;
                commit(true, &mut || {
                    store.activate_selection(target, &source_revision)?;
                    profiles::set_active(Some(target.clone()));
                    Ok(())
                })?;
                Ok(())
            });
            if let Err(error) = attempt {
                let restored = match previous {
                    Some(ref selection) => profiles::load(selection).map(|_| ()),
                    None => {
                        profiles::set_active(None);
                        respire_app::memory::onnx::reset_sessions().and_then(|_| {
                            BgeEmbedder::load_model("m3")?
                                .probe("Respire rollback verification")
                                .map(|_| ())
                        })
                    }
                };
                return match restored {
                Ok(()) => Err(anyhow::anyhow!("model switch failed: {error:#}; previous selection restored and trial inference passed")),
                Err(recovery) => Err(anyhow::anyhow!("recovery_failed: model switch failed: {error:#}; previous model reload failed: {recovery:#}; semantic availability is unverified")),
            };
            }
            Ok(json!({"selection":target,"active_changed":true,"semantic":"ready"}))
        })
    })();
    result.map_err(|error| after_pending_cleanup(error, store.clear_pending_selection(Some(task_id))))
}

pub(crate) fn after_pending_cleanup(failure: anyhow::Error, cleanup: Result<()>) -> anyhow::Error {
    match cleanup {
        Err(error) if failure.is::<crate::model_progress::OperationStopped>() => {
            eprintln!("{failure:#}; pending cleanup failed: {error:#}");
            failure
        }
        Err(error) => error.context(format!("{failure:#}; pending cleanup failed")),
        Ok(()) => failure,
    }
}

pub(crate) fn record_switch_result(task_id: &str, result: Result<&Value, &anyhow::Error>) -> Value {
    let state = match result {
        Ok(result) => {
            json!({"id":task_id,"state":"ready","active_changed":true,"semantic":"ready","result":result})
        }
        Err(error) => {
            let error = format!("{error:#}");
            let semantic = if error.contains("recovery_failed") {
                "unverified"
            } else if error.contains("previous selection restored and trial inference passed") {
                "unchanged"
            } else if profile_state()["semantic"] == "unverified" {
                "unverified"
            } else {
                "unchanged"
            };
            json!({"id":task_id,"state":"failed","active_changed":false,"error":error,"semantic":semantic})
        }
    };
    set_profile_state(state.clone());
    state
}

struct RunningGuard {
    status: bool,
    light: bool,
}

impl Drop for RunningGuard {
    fn drop(&mut self) {
        RUNNING.fetch_sub(1, Ordering::AcqRel);
        if self.light {
            LIGHT_RUNNING.fetch_sub(1, Ordering::AcqRel);
        }
        if self.status {
            RUNNING_STATUS.fetch_sub(1, Ordering::AcqRel);
        }
        wake_dispatcher();
    }
}

struct ClassifyGuard;
impl Drop for ClassifyGuard {
    fn drop(&mut self) {
        SYNC_CONTEXT.with(|context| context.set(None));
        CLASSIFY_RUNNING.store(false, Ordering::Release);
    }
}
