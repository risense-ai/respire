//! Admit on the owner thread, then run inference without the serving write gate.
use super::{
    rest_dispatch::{self, Access},
    transport::{self, RestScope},
    Problem, V1Result,
};
use respire_app::{
    auth::{ModelSwitchVault, RuntimeLibrary},
    core_sdk::profiles,
    transport::local::LocalStore,
};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tokio::sync::Semaphore;

static RECALL_QUEUE: Semaphore = Semaphore::const_new(32);
static RECALL_BUDGET: Semaphore = Semaphore::const_new(8);
static RECALL_OWNER_BUDGET: Semaphore = Semaphore::const_new(8);

#[cfg(test)]
static PAUSE: std::sync::Mutex<Option<tokio::sync::oneshot::Sender<()>>> =
    std::sync::Mutex::new(None);

#[cfg(test)]
pub(super) fn pause_next() -> anyhow::Result<tokio::sync::oneshot::Receiver<()>> {
    let (send, receive) = tokio::sync::oneshot::channel();
    *PAUSE
        .lock()
        .map_err(|_| anyhow::anyhow!("recall pause poisoned"))? = Some(send);
    Ok(receive)
}

struct PreparedRecall {
    scope: RestScope,
    db_path: PathBuf,
    active_selection: Option<profiles::Selection>,
    active_device_space: Option<String>,
    main_space: String,
    vault: ModelSwitchVault,
    installation_dir: PathBuf,
    _in_flight: crate::rpc_serve::V1RecallInFlightGuard,
}

pub(super) struct RecallContext<'a> {
    pub(super) store: &'a LocalStore,
    pub(super) library: RuntimeLibrary<'a>,
    pub(super) scope: &'a RestScope,
    prepared: &'a PreparedRecall,
    cancelled: &'a AtomicBool,
}

impl RecallContext<'_> {
    pub(super) fn memory_space(&self, requested: Option<String>) -> V1Result<String> {
        if let Some(id) = requested.or_else(|| self.prepared.active_device_space.clone()) {
            return Ok(id);
        }
        Ok(self.prepared.main_space.clone())
    }

    pub(super) fn with_memory_store<T>(
        &self,
        requested: Option<String>,
        run: impl FnOnce(&LocalStore, bool) -> V1Result<T>,
    ) -> V1Result<T> {
        let selected = requested.or_else(|| self.prepared.active_device_space.clone());
        if let Some(id) = selected
            .as_deref()
            .filter(|id| super::reads::is_device_local_space(Some(id)))
        {
            return self
                .prepared
                .vault
                .with_device_space_read_only(
                    &self.scope.account,
                    &self.scope.canonical_profile,
                    &self.prepared.installation_dir,
                    id,
                    || !self.cancelled.load(Ordering::Acquire) && self.scope.bearer_is_current(),
                    |store| {
                        profiles::scoped(
                            store
                                .active_selection()
                                .map_err(|_| transport::unavailable())?,
                            || Ok(run_with_pause(|| run(store, true))),
                        )
                        .map_err(|_| transport::unavailable())?
                    },
                )
                .map_err(|_| transport::unavailable())?
                .ok_or_else(missing_space)?;
        }
        if selected
            .as_deref()
            .is_some_and(|id| id != self.prepared.main_space)
        {
            return Err(missing_space());
        }
        run_with_pause(|| run(self.store, false))
    }

    pub(super) fn check_space(&self, requested: Option<String>) -> V1Result<()> {
        self.with_memory_store(requested, |_, local| {
            if local {
                Err(Problem::new(
                    axum::http::StatusCode::CONFLICT,
                    "space_operation_unavailable",
                    "This operation is unavailable in a device-local space",
                ))
            } else {
                Ok(())
            }
        })
    }
}

fn missing_space() -> Problem {
    Problem::new(
        axum::http::StatusCode::NOT_FOUND,
        "space_not_found",
        "Space not found",
    )
}

struct CancelOnDrop(Arc<AtomicBool>);
impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

pub(super) async fn submit_recall<T, F>(scope: RestScope, run: F) -> V1Result<T>
where
    T: Send + 'static,
    F: for<'a> FnOnce(&RecallContext<'a>) -> V1Result<T> + Send + 'static,
{
    submit_inference(scope, Access::Read, run).await
}

pub(super) async fn submit_inference<T: Send + 'static>(scope: RestScope, access: Access,
    run: impl FnOnce(&RecallContext<'_>) -> V1Result<T> + Send + 'static) -> V1Result<T> {
    let started = Instant::now();
    let _queued = RECALL_QUEUE
        .try_acquire()
        .map_err(|_| transport::unavailable().with_phase("queue_full"))?;
    let deadline = started + Duration::from_secs(2);
    let permit = tokio::time::timeout_at(
        tokio::time::Instant::from_std(deadline),
        RECALL_BUDGET.acquire(),
    )
    .await
    .map_err(|_| transport::unavailable().with_phase_since("queue_timeout", started))?
    .map_err(|_| transport::unavailable())?;
    let cancelled = Arc::new(AtomicBool::new(false));
    let _cancel = CancelOnDrop(Arc::clone(&cancelled));
    let owner_permit = tokio::time::timeout_at(
        tokio::time::Instant::from_std(deadline),
        RECALL_OWNER_BUDGET.acquire(),
    )
    .await
    .map_err(|_| transport::unavailable().with_phase_since("queue_timeout", started))?
    .map_err(|_| transport::unavailable())?;
    let remaining = deadline.saturating_duration_since(Instant::now());
    let prepared = rest_dispatch::submit_with_wait(scope.clone(), access, remaining, move |ctx| {
        let _owner_permit = owner_permit;
        let in_flight = crate::rpc_serve::V1RecallInFlightGuard::try_start()
            .map_err(|_| transport::unavailable())?
            .ok_or_else(transport::unavailable)?;
        Ok(PreparedRecall {
            scope,
            db_path: ctx
                .store
                .database_path()
                .ok_or_else(transport::unavailable)?,
            active_selection: ctx
                .store
                .active_selection()
                .map_err(|_| transport::unavailable())?,
            active_device_space: ctx
                .library
                .active_device_space(ctx.ownership)
                .map_err(|_| transport::unavailable())?,
            main_space: super::reads::space_id(ctx)?,
            vault: ctx.library.model_switch_vault(),
            installation_dir: respire_app::service::main_data_dir()
                .canonicalize()
                .map_err(|_| transport::unavailable())?,
            _in_flight: in_flight,
        })
    })
    .await?;
    tokio::task::spawn_blocking(move || {
        let _permits = (permit, _queued);
        let _identity = crate::rpc_serve::SCOPE_EXECUTION
            .try_read()
            .map_err(|_| transport::unavailable().with_phase_since("store_not_ready", started))?;
        if cancelled.load(Ordering::Acquire) {
            return Err(transport::unavailable());
        }
        if !prepared.scope.bearer_is_current() {
            return Err(transport::unauthorized());
        }
        let result =
            respire_app::core_sdk::with_index_root(Some(&prepared.scope.canonical_profile), || {
                let store = LocalStore::open_read_only(&prepared.db_path)?;
                profiles::scoped(prepared.active_selection.clone(), || {
                    prepared.vault.with_library(
                        &prepared.scope.account,
                        &prepared.scope.canonical_profile,
                        |library| {
                            let ctx = RecallContext {
                                store: &store,
                                library,
                                scope: &prepared.scope,
                                prepared: &prepared,
                                cancelled: &cancelled,
                            };
                            Ok(run(&ctx))
                        },
                    )
                })
            });
        drop(_identity);
        transport::with_scope(&prepared.scope, || Ok(()))?;
        if cancelled.load(Ordering::Acquire) {
            return Err(transport::unavailable());
        }
        result.map_err(|_| transport::unavailable())?
    })
    .await
    .map_err(|_| transport::unavailable())?
}

pub(super) async fn submit_recall_query_log(
    scope: RestScope,
    run: impl for<'a> FnOnce(&rest_dispatch::LibraryContext<'a>) -> V1Result<Option<String>>
        + Send
        + 'static,
) -> V1Result<Option<String>> {
    let Ok(owner_permit) = RECALL_OWNER_BUDGET.try_acquire() else {
        respire_logging::warn(format_args!(
            "recall query_log skipped: code=runtime_unavailable phase=queue_full"
        ));
        return Ok(None);
    };
    match rest_dispatch::submit(scope, Access::Read, move |ctx| {
        let _owner_permit = owner_permit;
        run(ctx)
    })
    .await
    {
        Ok(id) => Ok(id),
        Err(err)
            if matches!(
                err.status(),
                axum::http::StatusCode::UNAUTHORIZED | axum::http::StatusCode::CONFLICT
            ) =>
        {
            Err(err)
        }
        Err(err) => {
            respire_logging::warn(format_args!("recall query_log skipped: code={}", err.code()));
            Ok(None)
        }
    }
}

fn run_with_pause<T>(run: impl FnOnce() -> T) -> T {
    #[cfg(test)]
    {
        let notify = PAUSE.lock().ok().and_then(|mut slot| slot.take());
        if let Some(notify) = notify {
            let _ = notify.send(());
            std::thread::sleep(std::time::Duration::from_millis(2700));
        }
    }
    run()
}
