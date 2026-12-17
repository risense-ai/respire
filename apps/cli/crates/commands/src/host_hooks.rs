//! Injection point for services that stay in the CLI host binary.
//!
//! The shared worker and engine call the accessor functions in this module;
//! the binary installs the host implementations once at startup through
//! [`install`]. Unset hooks fall back conservatively so shared-crate tests
//! never need the host wiring.

use std::sync::OnceLock;

pub type ForegroundProgress = fn(&str) -> anyhow::Result<serde_json::Value>;

#[derive(Default)]
pub struct HostHooks {
    pub foreground_progress: Option<ForegroundProgress>,
}

static FOREGROUND_PROGRESS: OnceLock<ForegroundProgress> = OnceLock::new();

/// Install the host implementations. Returns `false` when a previous installer
/// already ran; the first installation wins.
pub fn install(hooks: HostHooks) -> bool {
    hooks
        .foreground_progress
        .map(|hook| FOREGROUND_PROGRESS.set(hook).is_ok())
        .unwrap_or(true)
}

/// Poll a remote foreground command's progress through the host RPC client.
pub fn foreground_progress(id: &str) -> anyhow::Result<serde_json::Value> {
    match FOREGROUND_PROGRESS.get() {
        Some(hook) => hook(id),
        None => Err(anyhow::anyhow!(
            "runtime progress is unavailable in this process"
        )),
    }
}
