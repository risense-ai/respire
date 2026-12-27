use std::{
    sync::atomic::{AtomicU64, AtomicU8, Ordering},
    time::{Duration, Instant},
};
use tokio::{sync::oneshot, time};

use super::{transport, Problem, V1Result};

const QUEUED: u8 = 0;
const PREPARING: u8 = 1;
const ADMITTED: u8 = 2;
const ABANDONED: u8 = 3;
pub(super) const COMMIT_WAIT: Duration = Duration::from_secs(2);

static PUBLICATIONS_ADMITTED: AtomicU64 = AtomicU64::new(0);
static PUBLICATIONS_ABANDONED: AtomicU64 = AtomicU64::new(0);
static MAX_QUEUE_WAIT_MS: AtomicU64 = AtomicU64::new(0);
static MAX_PREPARE_MS: AtomicU64 = AtomicU64::new(0);

pub(in crate::runtime_http) fn publication_diagnostics() -> serde_json::Value {
    serde_json::json!({
        "admitted": PUBLICATIONS_ADMITTED.load(Ordering::Relaxed),
        "abandoned": PUBLICATIONS_ABANDONED.load(Ordering::Relaxed),
        "max_queue_wait_ms": MAX_QUEUE_WAIT_MS.load(Ordering::Relaxed),
        "max_prepare_ms": MAX_PREPARE_MS.load(Ordering::Relaxed),
    })
}

#[derive(Default)]
pub(in crate::runtime_http::v1) struct Admission {
    state: AtomicU8,
    admitted: tokio::sync::Notify,
    prepare_offset_nanos: AtomicU64,
    prepare_start_ms: AtomicU64,
}

fn monotonic_ms(now: Instant) -> u64 {
    static ORIGIN: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    now.saturating_duration_since(*ORIGIN.get_or_init(|| now)).as_millis() as u64
}

impl Admission {
    // Only the owner starts preparation. Publish timing before exposing PREPARING.
    pub(in crate::runtime_http::v1) fn begin_prepare(
        &self, started: Instant, now: Instant, prepare_wait: Duration,
    ) -> Option<Instant> {
        let offset = now.saturating_duration_since(started).as_nanos().min(u64::MAX as u128) as u64;
        self.prepare_offset_nanos.store(offset, Ordering::Release);
        self.prepare_start_ms.store(monotonic_ms(now), Ordering::Relaxed);
        self.state.compare_exchange(QUEUED, PREPARING, Ordering::AcqRel, Ordering::Acquire).ok()?;
        MAX_QUEUE_WAIT_MS.fetch_max(offset / 1_000_000, Ordering::Relaxed);
        Some(self.prepare_deadline(started, prepare_wait))
    }

    #[cfg(test)]
    pub(in crate::runtime_http::v1) fn begin_prepare_for_test(&self) {
        let started = Instant::now();
        assert!(self.begin_prepare(started, started, Duration::ZERO).is_some());
    }

    pub(super) fn prepare_deadline(&self, started: Instant, prepare_wait: Duration) -> Instant {
        started + Duration::from_nanos(self.prepare_offset_nanos.load(Ordering::Acquire)) + prepare_wait
    }

    pub(in crate::runtime_http::v1) fn admit(&self) -> bool {
        if self.state.compare_exchange(PREPARING, ADMITTED, Ordering::AcqRel, Ordering::Acquire).is_err() {
            return false;
        }
        self.admitted.notify_waiters();
        PUBLICATIONS_ADMITTED.fetch_add(1, Ordering::Relaxed);
        let elapsed = monotonic_ms(Instant::now()).saturating_sub(self.prepare_start_ms.load(Ordering::Relaxed));
        MAX_PREPARE_MS.fetch_max(elapsed, Ordering::Relaxed);
        true
    }

    pub(super) fn abandon_queued(&self) -> bool {
        self.abandon_through(QUEUED)
    }

    pub(super) fn abandon(&self) -> bool {
        self.abandon_through(PREPARING)
    }

    fn abandon_through(&self, last: u8) -> bool {
        if self.state.fetch_update(Ordering::AcqRel, Ordering::Acquire, |state| {
            (state <= last).then_some(ABANDONED)
        }).is_err() {
            return false;
        }
        PUBLICATIONS_ABANDONED.fetch_add(1, Ordering::Relaxed);
        true
    }

    fn admitted(&self) -> bool {
        self.state.load(Ordering::Acquire) == ADMITTED
    }
}

pub(super) fn outcome_unknown() -> Problem {
    Problem::new(
        axum::http::StatusCode::CONFLICT,
        "space_create_outcome_unknown",
        "Local space creation outcome is unknown; do not retry automatically",
    )
}

fn complete<T>(
    admission: &Admission,
    started: std::time::Instant,
    result: Result<V1Result<T>, oneshot::error::RecvError>,
    unknown: fn() -> Problem,
    allow_original: bool,
) -> V1Result<T> {
    match result {
        Ok(Ok(value)) if admission.admitted() || allow_original => Ok(value),
        Ok(Ok(_)) => Err(transport::unavailable()),
        _ if admission.admitted() => Err(unknown().with_phase_since("commit_unknown", started)),
        Ok(Err(error)) => Err(error),
        Err(_) => Err(transport::unavailable()),
    }
}

pub(in crate::runtime_http::v1) async fn await_publication<T>(
    admission: &Admission,
    mut receiver: oneshot::Receiver<V1Result<T>>,
    started: std::time::Instant,
    queue_deadline: std::time::Instant,
    prepare_wait: Duration,
    commit_wait: Duration,
    unknown: fn() -> Problem,
    allow_original: bool,
) -> V1Result<T> {
    let admitted = admission.admitted.notified();
    tokio::pin!(admitted);
    admitted.as_mut().enable();
    let mut deadline = queue_deadline;
    let mut queued = true;
    while !admission.admitted() {
        tokio::select! {
            result = &mut receiver => return complete(admission, started, result, unknown, allow_original),
            _ = &mut admitted => break,
            _ = time::sleep_until(time::Instant::from_std(deadline)) => {
                if queued {
                    if admission.abandon_queued() {
                        return Err(transport::unavailable().with_phase_since("queue_timeout", started));
                    }
                    queued = false;
                    deadline = admission.prepare_deadline(started, prepare_wait);
                } else if admission.abandon() || !admission.admitted() {
                    return Err(transport::unavailable().with_phase_since("check_timeout", started));
                }
            }
        }
    }
    match time::timeout(commit_wait, receiver).await {
        Ok(result) => complete(admission, started, result, unknown, allow_original),
        Err(_) => Err(unknown().with_phase_since("commit_unknown", started)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{http::StatusCode, response::IntoResponse};

    #[test]
    fn deadline_abandon_prevents_later_admission() {
        tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap()
            .block_on(async {
                for phase in ["queue_timeout", "check_timeout"] {
                    let admission = Admission::default();
                    let (_pending, receipt) = oneshot::channel::<V1Result<()>>();
                    let started = Instant::now() - Duration::from_secs(1);
                    if phase == "check_timeout" {
                        admission.begin_prepare_for_test();
                    }
                    let rejected = await_publication(&admission, receipt, started, started,
                        Duration::ZERO, Duration::ZERO, outcome_unknown, false).await.unwrap_err();
                    assert_eq!(rejected.body()["phase"], phase);
                    assert_eq!(rejected.into_response().status(), StatusCode::SERVICE_UNAVAILABLE);
                    assert_eq!(admission.state.load(Ordering::Acquire), ABANDONED);
                    assert!(admission.begin_prepare(started, started, Duration::ZERO).is_none());
                    assert!(!admission.admit());
                }
            });
    }

    #[tokio::test]
    async fn admission_starts_commit_wait_without_waiting_for_preparation_timeout() {
        for queue_wait in [Duration::ZERO, Duration::from_secs(2)] {
            let admission = Admission::default();
            let (_pending, receipt) = oneshot::channel::<V1Result<()>>();
            let started = Instant::now();
            let prepare_wait = Duration::from_secs(5);
            let commit_wait = Duration::from_millis(50);
            assert!(admission.begin_prepare(started, started, prepare_wait).is_some());
            let publish = async {
                time::sleep(Duration::from_millis(20)).await;
                assert!(admission.admit());
                Instant::now()
            };
            let wait = await_publication(&admission, receipt, started, started + queue_wait,
                prepare_wait, commit_wait, outcome_unknown, false);
            let (result, admitted_at) = tokio::join!(wait, publish);
            let elapsed = admitted_at.elapsed();
            assert!(elapsed >= commit_wait && elapsed < Duration::from_secs(1), "{elapsed:?}");
            let problem = result.unwrap_err();
            assert_eq!(problem.body()["phase"], "commit_unknown");
            assert_eq!(problem.into_response().status(), StatusCode::CONFLICT);
        }
    }

    #[test]
    fn committed_or_uncertain_publication_is_not_a_definitive_failure() {
        tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap()
            .block_on(async {
                let admission = Admission::default();
                admission.begin_prepare_for_test();
                assert!(admission.admit());
                assert!(!admission.abandon());
                let elapsed = std::time::Instant::now() - Duration::from_secs(1);
                let (_pending, receipt) = oneshot::channel::<V1Result<()>>();
                let unknown = await_publication(&admission, receipt, elapsed, elapsed, Duration::ZERO, Duration::ZERO, outcome_unknown, false)
                    .await.expect_err("no outcome receipt after publication admission");
                assert_eq!(unknown.body()["phase"], "commit_unknown");
                assert_eq!(unknown.into_response().status(), StatusCode::CONFLICT);

                let (writer, receipt) = oneshot::channel::<V1Result<()>>();
                writer.send(Err(transport::unavailable())).expect("receiver alive");
                let unknown = await_publication(&admission, receipt, elapsed, elapsed, Duration::ZERO, Duration::ZERO, outcome_unknown, false)
                    .await.expect_err("admitted I/O may already have published");
                assert_eq!(unknown.into_response().status(), StatusCode::CONFLICT);

                let (writer, receipt) = oneshot::channel::<V1Result<()>>();
                writer.send(Ok(())).expect("receiver alive");
                await_publication(&admission, receipt, elapsed, elapsed, Duration::ZERO, Duration::ZERO, outcome_unknown, false)
                    .await.expect("actual receipt is returned");
            });
    }
}
