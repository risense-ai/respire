use std::io;

use super::ModelJobRoot;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetainedSlot {
    pub slot: String,
    pub reason: String,
}

#[derive(Debug, Default)]
pub struct ReclaimReport {
    pub reclaimed: usize,
    /// Entries that disappeared between enumeration and cleanup.
    pub skipped: usize,
    pub retained: Vec<RetainedSlot>,
}

#[derive(Debug)]
struct ClaimFailure {
    cause: io::Error,
    report: ReclaimReport,
}

impl std::fmt::Display for ClaimFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.cause)?;
        if !self.report.retained.is_empty() {
            formatter.write_str("; retained slots: ")?;
        }
        for (index, entry) in self.report.retained.iter().enumerate() {
            if index > 0 {
                formatter.write_str(", ")?;
            }
            write!(formatter, "{}: {}", entry.slot, entry.reason)?;
        }
        if self.report.skipped > 0 {
            write!(formatter, "; skipped missing entries: {}", self.report.skipped)?;
        }
        Ok(())
    }
}

impl std::error::Error for ClaimFailure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.cause)
    }
}

impl ReclaimReport {
    pub fn from_claim_error(error: &io::Error) -> Option<&Self> {
        Some(&error.get_ref()?.downcast_ref::<ClaimFailure>()?.report)
    }
}

// Inspectors use native slot locks too. Keep them out of the reclaim-to-claim interval.
static SCAN: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn scan_guard() -> io::Result<std::sync::MutexGuard<'static, ()>> {
    SCAN.lock()
        .map_err(|_| io::Error::other("model slot scan lock poisoned"))
}

impl ModelJobRoot {
    pub fn slot_name(&self) -> &'static str {
        self.slot_name
    }

    pub fn paths(&self) -> io::Result<(&Path, PathBuf, PathBuf)> {
        let root = self.root()?;
        Ok((root, root.join("index"), root.join("scratch")))
    }

    pub fn inspect_retained_slots(base: &Path) -> io::Result<ReclaimReport> {
        let _guard = scan_guard()?;
        Self::scan_slots(base, false)
    }

    pub fn reclaim_stale_slots(base: &Path) -> io::Result<ReclaimReport> {
        let _guard = scan_guard()?;
        Self::scan_slots(base, true)
    }

    pub fn claim_after_reclaim(base: &Path) -> io::Result<(Self, ReclaimReport)> {
        let _guard = scan_guard()?;
        let report = Self::scan_slots(base, true)?;
        match Self::create(base) {
            Ok(root) => Ok((root, report)),
            Err(cause) => Err(io::Error::new(cause.kind(), ClaimFailure { cause, report })),
        }
    }
}

pub(super) fn scan(
    mut slot: impl FnMut(&str, &mut EntryFailures) -> io::Result<bool>,
) -> ReclaimReport {
    let mut report = ReclaimReport::default();
    for name in SLOTS {
        let mut failures = EntryFailures::default();
        let result = slot(name, &mut failures);
        let suffix = if result.is_err() { failures.sweep_suffix() } else { "" };
        match result.and_then(|removed| failures.result().map(|()| removed)) {
            Ok(true) => report.reclaimed += 1,
            Ok(false) => (),
            Err(error) if error.kind() == io::ErrorKind::NotFound => failures.skipped += 1,
            Err(error) => report.retained.push(RetainedSlot {
                slot: name.to_owned(),
                reason: format!("{error}{suffix}"),
            }),
        }
        report.skipped += failures.skipped;
    }
    report
}

// Sweep verified entries in one pass, even if an unremovable sibling or
// non-empty index means the slot must be retained afterward.
#[derive(Default)]
pub(super) struct EntryFailures {
    pub(super) count: usize,
    pub(super) removed_any: bool,
    reasons: Vec<String>,
    skipped: usize,
}

impl EntryFailures {
    pub(super) fn record(&mut self, name: &impl std::fmt::Debug, result: io::Result<()>) {
        let Err(error) = result else { return };
        if error.kind() == io::ErrorKind::NotFound {
            self.skipped += 1;
        } else {
            self.count += 1;
            if self.reasons.len() < 8 {
                self.reasons.push(format!("{name:?}: {error}"));
            }
        }
    }

    pub(super) fn result(&self) -> io::Result<()> {
        if self.count == 0 {
            return Ok(());
        }
        let mut reason = self.reasons.join(", ");
        let omitted = self.count - self.reasons.len();
        if omitted > 0 {
            reason.push_str(&format!(", +{omitted} more"));
        }
        reason.push_str(self.sweep_suffix());
        Err(io::Error::other(reason))
    }

    fn sweep_suffix(&self) -> &'static str {
        if self.removed_any { " (partially swept)" } else { "" }
    }
}

const PREFIX: &str = "job-";
pub(super) const SLOTS: [&str; 4] = [
    ".model-switch-slot-0",
    ".model-switch-slot-1",
    ".model-switch-slot-2",
    ".model-switch-slot-3",
];

pub(super) fn job_name() -> io::Result<String> {
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(|_| io::Error::other("model job entropy unavailable"))?;
    let mut name = PREFIX.to_owned();
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for byte in nonce {
        name.push(char::from(HEX[usize::from(byte >> 4)]));
        name.push(char::from(HEX[usize::from(byte & 15)]));
    }
    Ok(name)
}

pub(super) fn limit() -> io::Error {
    io::Error::other("too many retained private model jobs")
}

pub(super) fn is_job_name(name: &str) -> bool {
    name.strip_prefix(PREFIX).is_some_and(|nonce| {
        nonce.len() == 32
            && nonce
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    })
}

#[path = "model_job_tests.rs"]
#[cfg(all(test, feature = "test-private-space-root"))]
pub(super) mod tests;
