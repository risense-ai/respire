//! Two-way ciphertext sync flow shared by engine arms, the status report and
//! the runtime's background sync worker.
//!
//! Live progress state (`SYNC_LIVE`), the retry policy and the tracked sync
//! entry points migrated verbatim from the CLI binary; runtime-worker
//! interaction goes through the shared `rpc_worker` module.

use std::sync::Mutex;

use anyhow::{anyhow, Result};

use respire_app::sync::SyncStats;
use respire_app::login_transaction::local_binding::BoundSync;

use crate::progress;
// The worker face keeps its `rpc::` call spelling from the extraction source.
use crate::rpc_worker as rpc;

pub struct SyncLive {
    pub phase: String,
    pub pulled: u64,
    pub pushed: u64,
    pub remote_alive: u64,
    pub pending: i64,
    pub conflicts: i64,
    pub error: String,
}

struct SyncLiveState {
    live: SyncLive,
    generation: Option<usize>,
}

impl SyncLive {
    const fn empty() -> Self {
        Self {
            phase: String::new(),
            pulled: 0,
            pushed: 0,
            remote_alive: 0,
            pending: 0,
            conflicts: 0,
            error: String::new(),
        }
    }
}

static SYNC_LIVE: Mutex<SyncLiveState> = Mutex::new(SyncLiveState {
    live: SyncLive::empty(),
    generation: None,
});

pub fn sync_live() -> SyncLive {
    let guard = SYNC_LIVE.lock().unwrap_or_else(|err| err.into_inner());
    let current_gen = rpc::global_generation();
    if guard.generation.is_some_and(|g| g != current_gen) {
        return SyncLive::empty();
    }
    SyncLive {
        phase: guard.live.phase.clone(),
        pulled: guard.live.pulled,
        pushed: guard.live.pushed,
        remote_alive: guard.live.remote_alive,
        pending: guard.live.pending,
        conflicts: guard.live.conflicts,
        error: guard.live.error.clone(),
    }
}

pub(crate) fn clear_sync_live() {
    let mut guard = SYNC_LIVE.lock().unwrap_or_else(|err| err.into_inner());
    guard.live = SyncLive::empty();
    guard.generation = Some(rpc::global_generation());
}

#[cfg(test)]
pub(crate) struct SyncLiveTestGuard {
    prev_conflicts: i64,
    prev_remote_alive: u64,
    prev_generation: Option<usize>,
}

#[cfg(test)]
impl Drop for SyncLiveTestGuard {
    fn drop(&mut self) {
        let mut guard = SYNC_LIVE.lock().unwrap_or_else(|err| err.into_inner());
        guard.live.conflicts = self.prev_conflicts;
        guard.live.remote_alive = self.prev_remote_alive;
        guard.generation = self.prev_generation;
    }
}

#[cfg(test)]
pub(crate) fn override_sync_live_counts_for_test(conflicts: i64, remote_alive: u64) -> SyncLiveTestGuard {
    let mut guard = SYNC_LIVE.lock().unwrap_or_else(|err| err.into_inner());
    let prev = SyncLiveTestGuard {
        prev_conflicts: guard.live.conflicts,
        prev_remote_alive: guard.live.remote_alive,
        prev_generation: guard.generation,
    };
    guard.live.conflicts = conflicts;
    guard.live.remote_alive = remote_alive;
    guard.generation = Some(rpc::global_generation());
    prev
}

const SYNC_ATTEMPTS: u32 = 3;
pub fn is_retriable_sync_error(err: &anyhow::Error) -> bool {
    for cause in err.chain() {
        if let Some(ureq::Error::Transport(_)) = cause.downcast_ref::<ureq::Error>() {
            return true;
        }
    }
    let text = format!("{err:#}").to_ascii_lowercase();
    text.contains("timed out")
        || text.contains("timeout")
        || text.contains("connection reset")
        || text.contains("connection refused")
        || text.contains("connection aborted")
}

/// Run a sync attempt up to three times. Only transport failures retry.
/// Backoff is 1s then 2s. Protocol and epoch errors return immediately.
pub fn run_sync_attempts<T>(mut once: impl FnMut() -> Result<T>) -> Result<T> {
    let mut last = None;
    for attempt in 0..SYNC_ATTEMPTS {
        match once() {
            Ok(value) => return Ok(value),
            Err(err) if attempt + 1 < SYNC_ATTEMPTS && is_retriable_sync_error(&err) => {
                progress::phase("\u{540c}\u{6b65}\u{8fde}\u{63a5}\u{5931}\u{8d25}\u{ff1b}\u{7b49}\u{5f85}\u{91cd}\u{8bd5}", "Sync connection failed; waiting to retry");
                let pause = if cfg!(test) {
                    std::time::Duration::from_millis(0)
                } else {
                    std::time::Duration::from_secs(1_u64 << attempt)
                };
                last = Some(err);
                if !pause.is_zero() {
                    std::thread::sleep(pause);
                }
            }
            Err(err) => return Err(err),
        }
    }
    Err(last.unwrap_or_else(|| anyhow!("sync failed")))
}

struct RuntimeSyncControl<'a> {
    binding: &'a BoundSync<'a>,
    generation: usize,
}
impl respire_app::sync::SyncControl for RuntimeSyncControl<'_> {
    fn progress(&self, phase: &str) {
        match phase {
            "capabilities" => progress::phase("\u{534f}\u{5546}\u{540c}\u{6b65}\u{534f}\u{8bae}\u{ff1b}\u{7b49}\u{5f85}\u{670d}\u{52a1}\u{5668}", "Negotiating sync protocol; waiting for server"),
            "pull" => progress::phase("\u{4e0b}\u{8f7d}\u{53d8}\u{66f4}\u{ff1b}\u{7b49}\u{5f85}\u{670d}\u{52a1}\u{5668}", "Downloading changes; waiting for server"),
            "push" => progress::phase("\u{4e0a}\u{4f20}\u{53d8}\u{66f4}\u{ff1b}\u{7b49}\u{5f85}\u{670d}\u{52a1}\u{5668}\u{786e}\u{8ba4}", "Uploading changes; waiting for server acknowledgement"),
            "apply" => progress::phase("\u{4fdd}\u{5b58}\u{540c}\u{6b65}\u{6570}\u{636e}", "Saving synchronized data"),
            "materialize" => progress::phase("\u{89e3}\u{5bc6}\u{540c}\u{6b65}\u{6570}\u{636e}", "Decrypting synchronized data"),
            "conflicts" => progress::phase("\u{68c0}\u{67e5}\u{540c}\u{6b65}\u{51b2}\u{7a81}", "Checking sync conflicts"),
            "verify" => progress::phase("\u{6838}\u{5bf9}\u{540c}\u{6b65}\u{7ed3}\u{679c}", "Verifying sync result"),
            _ => {}
        }
    }
    fn boundary_changed(&self) -> Result<()> {
        if rpc::worker_active() {
            rpc::invalidate_sync_boundary(self.generation)?;
        }
        Ok(())
    }
    fn local<T>(&self, action: impl FnOnce() -> Result<T>) -> Result<T> {
        if rpc::worker_active() {
            let _identity = crate::rpc_serve::SCOPE_EXECUTION.try_read()
                .map_err(|_| anyhow!("sync identity is changing"))?;
            rpc::sync_local(self.generation, || self.binding.local(action))
        } else {
            self.binding.local(action)
        }
    }
    fn remote<T>(&self, action: impl FnOnce() -> Result<T>) -> Result<T> {
        self.local(|| Ok(()))?;
        action()
    }
}
pub fn sync_phase<T>(action: impl FnOnce() -> Result<T>) -> Result<T> {
    if rpc::worker_active() {
        let _identity = crate::rpc_serve::SCOPE_EXECUTION.try_read()
            .map_err(|_| anyhow!("sync identity is changing"))?;
        rpc::sync_local(rpc::sync_generation(), action)
    } else {
        action()
    }
}
/// Offline inspection can show local versions and locked remote metadata.
/// Requests that contact the server must have a verified binding.
pub fn inspection_binding(
    local: &respire_app::transport::local::LocalStore,
    remote: bool,
) -> Result<Option<BoundSync<'_>>> {
    sync_phase(|| match BoundSync::open(local) {
        Ok(binding) => Ok(Some(binding)),
        Err(error) if remote => Err(error),
        Err(_) => Ok(None),
    })
}

pub fn sync_with_retry(
    binding: &BoundSync<'_>,
) -> Result<SyncStats> {
    let boundary = sync_phase(|| binding.store.outgoing_boundary())?;
    let boundary = rpc::sync_boundary().unwrap_or(boundary);
    run_sync_attempts(|| sync_tracked_boundary(binding, boundary))
}

pub fn sync_tracked(
    binding: &BoundSync<'_>,
) -> Result<SyncStats> {
    let boundary = sync_phase(|| binding.store.outgoing_boundary())?;
    let boundary = rpc::sync_boundary().unwrap_or(boundary);
    sync_tracked_boundary(binding, boundary)
}

pub fn read_remote_sync_history(
    binding: &BoundSync<'_>,
    epoch: &str,
    id: Option<&str>,
    op_id: Option<&str>,
    rev: Option<i64>,
) -> Result<Vec<respire_app::transport::protocol::Change>> {
    let mut history = std::collections::VecDeque::with_capacity(200);
    let mut after = 0;
    let mut until = None;
    loop {
        use respire_app::transport::MemoryTransport;
        sync_phase(|| binding.local(|| Ok(())))?;
        let page = binding.remote.pull_v2(epoch, after, until, false)?;
        sync_phase(|| binding.local(|| Ok(())))?;
        if page.epoch != epoch
            || page.cursor < after
            || page.cursor > page.until
            || (page.has_more && page.cursor == after)
            || until.is_some_and(|value| value != page.until)
        {
            anyhow::bail!("illegal history page");
        }
        let mut previous = after;
        for change in page.changes {
            if change.rev <= previous || change.rev > page.cursor {
                anyhow::bail!("illegal history version order");
            }
            previous = change.rev;
            if id.is_some_and(|value| change.blob.id != value)
                || op_id.is_some_and(|value| change.op_id.as_deref() != Some(value))
                || rev.is_some_and(|value| change.rev != value)
            {
                continue;
            }
            history.push_back(change);
            if op_id.is_some() || rev.is_some() {
                return Ok(history.into_iter().collect());
            }
            if history.len() > 200 {
                history.pop_front();
            }
        }
        after = page.cursor;
        until = Some(page.until);
        if !page.has_more {
            break;
        }
    }
    Ok(history.into_iter().rev().collect())
}
pub fn sync_tracked_boundary(
    binding: &BoundSync<'_>,
    boundary: i64,
) -> Result<SyncStats> {
    let generation = rpc::sync_generation();
    {
        let mut guard = SYNC_LIVE.lock().unwrap_or_else(|err| err.into_inner());
        if generation == rpc::global_generation() {
            guard.live.phase = "running".to_owned();
            guard.live.error.clear();
            guard.generation = Some(generation);
        }
    }
    let control = RuntimeSyncControl { generation, binding };
    let result = respire_app::sync::sync_controlled(&binding.keys, binding.store, &binding.remote, &control,
        rpc::worker_active().then_some(boundary));
    if result.as_ref().is_err_and(|error| error.is::<respire_app::transport::remote::SyncExpired>()) {
        sync_phase(|| binding.expire())?;
    }
    record_sync_result(generation, Some(&result));
    result
}

pub(crate) fn record_sync_result(generation: usize, result: Option<&Result<SyncStats>>) {
    let mut guard = SYNC_LIVE.lock().unwrap_or_else(|err| err.into_inner());
    if generation != rpc::global_generation() {
        return;
    }
    guard.generation = Some(generation);
    match result {
        Some(Ok(stats)) => {
            guard.live.phase = "ok".to_owned();
            guard.live.pulled = stats.pulled as u64;
            guard.live.pushed = stats.pushed as u64;
            guard.live.remote_alive = stats.remote_alive as u64;
            guard.live.pending = stats.pending;
            guard.live.conflicts = stats.conflicts;
            guard.live.error.clear();
        }
        Some(Err(error)) => {
            guard.live.phase = "err".to_owned();
            guard.live.error = format!("{error:#}");
        }
        None => {
            guard.live.phase = "idle".to_owned();
            guard.live.error.clear();
        }
    }
}
