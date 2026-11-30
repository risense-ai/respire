use super::{Ordering, GENERATION};
use respire_spawn::owner_credential::{ReclaimReport, RetainedSlot};
use serde_json::{json, Value};
use std::{io, sync::Mutex};

struct Snapshot {
    generation: usize,
    slots: Vec<RetainedSlot>,
    skipped: usize,
    error: Option<String>,
}

impl Snapshot {
    fn update(&mut self, current: usize, generation: usize, edit: impl FnOnce(&mut Self)) {
        // A scan can finish after Runtime advances to another generation.
        if generation != current {
            return;
        }
        if self.generation != generation {
            self.generation = generation;
            self.slots.clear();
            self.skipped = 0;
            self.error = None;
        }
        edit(self);
    }

    fn record_scan<T>(
        &mut self,
        result: &io::Result<T>,
        report: impl FnOnce(&T) -> &ReclaimReport,
    ) {
        match result {
            Ok(value) => {
                let report = report(value);
                self.slots.clone_from(&report.retained);
                self.skipped = report.skipped;
                self.error = None;
            }
            Err(error) => {
                if let Some(report) = ReclaimReport::from_claim_error(error) {
                    self.slots.clone_from(&report.retained);
                    self.skipped = report.skipped;
                } else {
                    self.slots.clear();
                    self.skipped = 0;
                }
                self.error = Some(error.to_string());
            }
        }
    }

    fn append_to(&self, status: &mut Value) {
        status["retained_switch_slots"] = super::retained_switch_slots(&self.slots);
        if self.skipped > 0 {
            status["retained_switch_slots_skipped"] = json!(self.skipped);
        }
        if let Some(error) = &self.error {
            status["retained_switch_slots_error"] = json!(error);
        }
    }
}

static SNAPSHOT: Mutex<Snapshot> = Mutex::new(Snapshot {
    generation: 0,
    slots: Vec::new(),
    skipped: 0,
    error: None,
});
// Order scans and cleanup reports without making status readers wait for disk I/O.
static WRITERS: Mutex<()> = Mutex::new(());

fn update(generation: usize, edit: impl FnOnce(&mut Snapshot)) -> io::Result<()> {
    let mut snapshot = SNAPSHOT
        .lock()
        .map_err(|_| io::Error::other("slot snapshot poisoned"))?;
    snapshot.update(GENERATION.load(Ordering::Acquire), generation, edit);
    Ok(())
}

pub(crate) fn scan<T>(
    generation: usize,
    inspect: impl FnOnce() -> io::Result<T>,
    report: impl FnOnce(&T) -> &ReclaimReport,
) -> io::Result<T> {
    let _writer = WRITERS
        .lock()
        .map_err(|_| io::Error::other("slot diagnostics lock poisoned"))?;
    let result = inspect();
    update(generation, |snapshot| snapshot.record_scan(&result, report))?;
    result
}

pub(crate) fn record(generation: usize, slot: &str, reason: &str) -> io::Result<()> {
    let _writer = WRITERS
        .lock()
        .map_err(|_| io::Error::other("slot diagnostics lock poisoned"))?;
    update(generation, |snapshot| {
        snapshot.slots.retain(|entry| entry.slot != slot);
        snapshot.slots.push(RetainedSlot {
            slot: slot.to_owned(),
            reason: reason.to_owned(),
        });
    })
}

pub(super) fn append_to(status: &mut Value) {
    match SNAPSHOT.lock() {
        Ok(snapshot) if snapshot.generation == GENERATION.load(Ordering::Acquire) => {
            snapshot.append_to(status);
        }
        Ok(_) => status["retained_switch_slots"] = json!([]),
        Err(_) => status["retained_switch_slots_error"] = json!("slot snapshot poisoned"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> Snapshot {
        Snapshot {
            generation: 2,
            slots: vec![RetainedSlot {
                slot: ".model-switch-slot-0".to_owned(),
                reason: "index is not empty".to_owned(),
            }],
            skipped: 2,
            error: None,
        }
    }

    #[test]
    fn plain_scan_error_clears_previous_slots_and_skipped_count() {
        let mut snapshot = snapshot();
        let mut status = json!({});
        snapshot.append_to(&mut status);
        assert_eq!(status["retained_switch_slots_skipped"], 2);
        let result = Err(io::Error::other("permission denied"));
        snapshot.update(2, 2, |snapshot| snapshot.record_scan(&result, |report| report));
        assert!(snapshot.slots.is_empty());
        let mut status = json!({});
        snapshot.append_to(&mut status);
        assert!(status.get("retained_switch_slots_skipped").is_none());
        assert_eq!(snapshot.error.as_deref(), Some("permission denied"));
    }

    #[test]
    fn stale_generation_cannot_replace_current_scan() {
        let mut snapshot = snapshot();
        let result = Err(io::Error::other("obsolete error"));
        snapshot.update(2, 1, |snapshot| snapshot.record_scan(&result, |report| report));
        assert_eq!(snapshot.slots.len(), 1);
        assert_eq!(snapshot.skipped, 2);
        assert!(snapshot.error.is_none());
        snapshot.update(3, 3, |_| {});
        assert_eq!(snapshot.generation, 3);
        assert!(snapshot.slots.is_empty());
        assert_eq!(snapshot.skipped, 0);
    }
}
