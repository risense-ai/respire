//! Typed, bounded local-Bearer work on the already-open serving library.
use axum::http::StatusCode;
use respire_app::{lock::LibraryLock, transport::local::LocalStore};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tokio::sync::oneshot;

use super::{owner_control, transport, transport::RestScope, Problem, V1Result};


#[path = "device_space_publication.rs"]
pub(super) mod device_space_publication;
pub(super) use device_space_publication::Admission;
use device_space_publication::{await_publication, COMMIT_WAIT};

struct AbandonPreparation {
    admission: Arc<Admission>,
    cancelled: Arc<AtomicBool>,
}

impl Drop for AbandonPreparation {
    fn drop(&mut self) {
        if self.admission.abandon() {
            self.cancelled.store(true, Ordering::Release);
        }
    }
}

/// Prepare normally. Only the final native publication competes with timeout
/// or disconnect; an admitted caller receives a receipt or an unknown outcome.
pub(super) async fn submit_device_space_create<T, F>(scope: RestScope, run: F) -> V1Result<T>
where
    T: Send + 'static,
    F: for<'a> FnOnce(&LibraryContext<'a>, &Admission) -> V1Result<T> + Send + 'static,
{
    submit_publication(scope, run, device_space_publication::outcome_unknown, false).await
}

pub(super) async fn submit_device_space_update<T, F>(scope: RestScope, run: F) -> V1Result<T>
where
    T: Send + 'static,
    F: for<'a> FnOnce(&LibraryContext<'a>, &Admission) -> V1Result<T> + Send + 'static,
{
    submit_publication(scope, run, || Problem::new(
        StatusCode::CONFLICT, "space_update_outcome_unknown",
        "Local space update outcome is unknown; do not retry automatically",
    ), false).await
}

pub(super) async fn submit_device_space_delete<T, F>(scope: RestScope, run: F) -> V1Result<T>
where
    T: Send + 'static,
    F: for<'a> FnOnce(&LibraryContext<'a>, &Admission) -> V1Result<T> + Send + 'static,
{
    submit_publication(scope, run, || Problem::new(
        StatusCode::CONFLICT, "space_delete_outcome_unknown",
        "Local space deletion outcome is unknown; do not retry automatically",
    ), false).await
}

pub(super) async fn submit_memory_write<T, F>(scope: RestScope, run: F) -> V1Result<T>
where
    T: Send + 'static,
    F: for<'a> FnOnce(&LibraryContext<'a>, &Admission) -> V1Result<T> + Send + 'static,
{
    submit_publication(scope, run, memory_write_unknown, true).await
}

pub(super) async fn submit_memory_create<T, F>(scope: RestScope, run: F) -> V1Result<T>
where
    T: Send + 'static,
    F: for<'a> FnOnce(&LibraryContext<'a>, &Admission) -> V1Result<T> + Send + 'static,
{
    submit_publication(scope, run, memory_write_unknown, false).await
}

pub(super) fn memory_write_unknown() -> Problem {
    Problem::new(
        StatusCode::CONFLICT,
        "memory_write_outcome_unknown",
        "Memory write outcome is unknown; do not retry automatically",
    ).with_phase("commit_unknown")
}

pub(super) async fn submit_publication<T, F>(
    scope: RestScope, run: F, unknown: fn() -> Problem, allow_original: bool,
) -> V1Result<T>
where
    T: Send + 'static,
    F: for<'a> FnOnce(&LibraryContext<'a>, &Admission) -> V1Result<T> + Send + 'static,
{
    let started = Instant::now();
    let deadline = started + REQUEST_WAIT;
    let cancelled = Arc::new(AtomicBool::new(false));
    let admission = Arc::new(Admission::default());
    let _abandon = AbandonPreparation {
        admission: Arc::clone(&admission),
        cancelled: Arc::clone(&cancelled),
    };
    let worker = Arc::clone(&admission);
    let receiver = enqueue(scope, Access::Write, started, deadline, cancelled, Some(Arc::clone(&admission)), move |ctx| {
        run(ctx, &worker)
    })?;
    await_publication(&admission, receiver, started, deadline, PREPARE_WAIT, COMMIT_WAIT, unknown, allow_original).await
}

const QUEUE_WAIT: Duration = Duration::from_secs(2);
const REQUEST_WAIT: Duration = QUEUE_WAIT;
const PREPARE_WAIT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy)]
pub(super) enum Access {
    Read,
    Write,
}

/// No key material or caller-selected profile. The store is already open
/// and cannot be retained outside the authorized serving callback.
pub(super) struct LibraryContext<'a> {
    pub(super) store: &'a LocalStore,
    pub(super) ownership: &'a LibraryLock,
    pub(super) library: respire_app::auth::RuntimeLibrary<'a>,
    pub(super) scope: &'a RestScope,
    deadline: Instant,
    cancelled: &'a AtomicBool,
}

impl LibraryContext<'_> {
    pub(super) fn may_commit(&self) -> bool {
        Instant::now() < self.deadline
            && !self.cancelled.load(Ordering::Acquire)
            && self.scope.bearer_is_current()
    }
}

type Completion = Box<dyn for<'a> FnOnce(V1Result<LibraryContext<'a>>) + Send>;

pub(super) struct Work {
    scope: RestScope,
    access: Access,
    started: Instant,
    deadline: Instant,
    cancelled: Arc<AtomicBool>,
    admission: Option<Arc<Admission>>,
    complete: Completion,
}

struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

pub(super) async fn submit<T, F>(scope: RestScope, access: Access, run: F) -> V1Result<T>
where
    T: Send + 'static,
    F: for<'a> FnOnce(&LibraryContext<'a>) -> V1Result<T> + Send + 'static,
{
    submit_with_wait(scope, access, REQUEST_WAIT, run).await
}

pub(super) async fn submit_backup_restore<T, F>(scope: RestScope, run: F) -> V1Result<T>
where
    T: Send + 'static,
    F: for<'a> FnOnce(&LibraryContext<'a>) -> V1Result<T> + Send + 'static,
{
    submit_with_wait(scope, Access::Write, Duration::from_secs(60), run).await
}

pub(super) async fn submit_with_wait<T, F>(
    scope: RestScope,
    access: Access,
    wait: Duration,
    run: F,
) -> V1Result<T>
where
    T: Send + 'static,
    F: for<'a> FnOnce(&LibraryContext<'a>) -> V1Result<T> + Send + 'static,
{
    let started = Instant::now();
    let deadline = started + wait;
    let cancelled = Arc::new(AtomicBool::new(false));
    let _cancel = CancelOnDrop(Arc::clone(&cancelled));
    let receiver = enqueue(scope, access, started, deadline, cancelled, None, run)?;
    match tokio::time::timeout_at(tokio::time::Instant::from_std(deadline), receiver).await {
        Ok(Ok(value)) => value,
        Ok(Err(_)) => Err(transport::unavailable()),
        Err(_) => Err(transport::unavailable().with_phase_since("queue_timeout", started)),
    }
}

pub(super) use super::recall_dispatch::submit_recall;

/// A background phase waits for the active dispatcher to finish or reject
/// its work. The deadline bounds queueing, including while draining.
pub(super) fn submit_sync<T, F>(scope: RestScope, run: F) -> V1Result<T>
where
    T: Send + 'static,
    F: for<'a> FnOnce(&LibraryContext<'a>) -> V1Result<T> + Send + 'static,
{
    let started = Instant::now();
    enqueue(
        scope,
        Access::Write,
        started,
        started + REQUEST_WAIT,
        Arc::new(AtomicBool::new(false)),
        None,
        run,
    )?.blocking_recv().map_err(|_| transport::unavailable())?
}

/// Queue a local operation whose ticket reports the result after HTTP acceptance.
pub(super) fn enqueue_write<F>(scope: RestScope, run: F) -> V1Result<()>
where
    F: for<'a> FnOnce(&LibraryContext<'a>) -> V1Result<()> + Send + 'static,
{
    enqueue_write_result(scope, run)?;
    Ok(())
}

pub(super) fn enqueue_write_result<F>(
    scope: RestScope,
    run: F,
) -> V1Result<oneshot::Receiver<V1Result<()>>>
where
    F: for<'a> FnOnce(&LibraryContext<'a>) -> V1Result<()> + Send + 'static,
{
    let started = Instant::now();
    enqueue(scope, Access::Write, started, started + REQUEST_WAIT,
        Arc::new(AtomicBool::new(false)), None, run)
}

fn enqueue<T, F>(
    scope: RestScope,
    access: Access,
    started: Instant,
    deadline: Instant,
    cancelled: Arc<AtomicBool>,
    admission: Option<Arc<Admission>>,
    run: F,
) -> V1Result<oneshot::Receiver<V1Result<T>>>
where
    T: Send + 'static,
    F: for<'a> FnOnce(&LibraryContext<'a>) -> V1Result<T> + Send + 'static,
{
    let (sender, receiver) = oneshot::channel();
    owner_control::enqueue_rest(Work {
        scope,
        access,
        started,
        deadline,
        cancelled,
        admission,
        complete: Box::new(move |context| {
            let _ = sender.send(context.and_then(|context| run(&context)));
        }),
    })?;
    Ok(receiver)
}

pub(super) fn service(work: Work, store: Option<&LocalStore>, ownership: &LibraryLock) -> Option<Work> {
    let Work {
        scope,
        access,
        started,
        deadline,
        cancelled,
        admission,
        complete,
    } = work;
    let mut complete = Some(complete);
    let expired = || cancelled.load(Ordering::Acquire) || Instant::now() >= deadline;
    if !expired() {
        let attempt = crate::rpc_serve::try_verified_owner_store_scope(
            |account, profile, instance, generation, vault_epoch, library| {
                let result = (|| {
                    if expired() {
                        return Err(transport::unavailable().with_phase_since("queue_timeout", started));
                    }
                    if !scope.matches(account, profile, instance, generation, vault_epoch) {
                        return Err(transport::unauthorized());
                    }
                    let store = store
                        .filter(|_| ownership.protects(profile).unwrap_or(false))
                        .ok_or_else(transport::unavailable)?;
                    respire_app::core_sdk::profiles::set_active(
                        store.active_selection().map_err(|_| transport::unavailable())?,
                    );
                    if matches!(access, Access::Write) {
                        respire_app::service::ensure_writable().map_err(|_| {
                            Problem::new(
                                StatusCode::FORBIDDEN,
                                "write_disabled",
                                "Workspace is read-only",
                            )
                        })?;
                    }
                    if expired() {
                        return Err(transport::unavailable().with_phase_since("queue_timeout", started));
                    }
                    let deadline = if let Some(admission) = admission.as_ref() {
                        let Some(prepare_deadline) = admission.begin_prepare(started, Instant::now(), PREPARE_WAIT) else {
                            return Err(transport::unavailable().with_phase_since("queue_timeout", started));
                        };
                        prepare_deadline
                    } else {
                        deadline
                    };
                    Ok(LibraryContext {
                        store,
                        ownership,
                        scope: &scope,
                        deadline,
                        cancelled: &cancelled,
                        library,
                    })
                })();
                if let Some(done) = complete.take() {
                    done(result);
                }
            },
        );
        if attempt.is_err() && !expired() {
            #[cfg(test)]
            super::writes::create_test_admission::note_deferred();
            return complete.map(|complete| Work { scope, access, started, deadline, cancelled, admission, complete });
        }
    }
    if let Some(done) = complete {
        let phase = if expired() { "queue_timeout" } else { "store_not_ready" };
        done(Err(transport::unavailable().with_phase_since(phase, started)));
    }
    None
}
