//! Process-local completion evidence, including native execution on CPU lanes.
use std::sync::atomic::{AtomicU64, Ordering};
static COMPLETED: AtomicU64 = AtomicU64::new(0);

/// Called only after a real model run returns, including a failed native run.
pub fn completed() {
    if let Ok(now) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        COMPLETED.fetch_max(now.as_secs(), Ordering::Relaxed);
    }
}

/// Inspection carries prior evidence without synthesizing a new completion.
pub fn last_inference_unix() -> Option<u64> {
    match COMPLETED.load(Ordering::Relaxed) { 0 => None, value => Some(value) }
}
