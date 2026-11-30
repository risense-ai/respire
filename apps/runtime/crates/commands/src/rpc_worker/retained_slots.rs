use super::{Ordering, GENERATION};
use respire_spawn::owner_credential::RetainedSlot;
use serde_json::{json, Value};
use std::{io, sync::Mutex};

struct Snapshot {
    generation: usize,
    slots: Vec<RetainedSlot>,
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
            self.error = None;
        }
        edit(self);
    }

    fn record_scan<T>(
        &mut self,
        result: &io::Result<T>,
        slots: impl FnOnce(&T) -> &[RetainedSlot],
    ) {
        match result {
            Ok(report) => {
                self.slots = slots(report).to_vec();
                self.error = None;
            }
            Err(error) => {
                if let Some(report) =
                    respire_spawn::owner_credential::ReclaimReport::from_claim_error(error)
                {
                    self.slots.clone_from(&report.retained);
                } else {
                    self.slots.clear();
                }
                self.error = Some(error.to_string());
            }
        }
    }
}

static SNAPSHOT: Mutex<Snapshot> = Mutex::new(Snapshot {
    generation: 0,
    slots: Vec::new(),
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
    slots: impl FnOnce(&T) -> &[RetainedSlot],
) -> io::Result<T> {
    let _writer = WRITERS
        .lock()
        .map_err(|_| io::Error::other("slot diagnostics lock poisoned"))?;
    let result = inspect();
    update(generation, |snapshot| snapshot.record_scan(&result, slots))?;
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
            status["retained_switch_slots"] = super::retained_switch_slots(&snapshot.slots);
            if let Some(error) = &snapshot.error {
                status["retained_switch_slots_error"] = json!(error);
            }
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
            error: None,
        }
    }

    #[test]
    fn plain_scan_error_clears_previous_slots() {
        let mut snapshot = snapshot();
        let result: io::Result<Vec<RetainedSlot>> = Err(io::Error::other("permission denied"));
        snapshot.update(2, 2, |snapshot| {
            snapshot.record_scan(&result, Vec::as_slice)
        });
        assert!(snapshot.slots.is_empty());
        assert_eq!(snapshot.error.as_deref(), Some("permission denied"));
    }

    #[test]
    fn stale_generation_cannot_replace_current_scan() {
        let mut snapshot = snapshot();
        let result: io::Result<Vec<RetainedSlot>> = Err(io::Error::other("obsolete error"));
        snapshot.update(2, 1, |snapshot| {
            snapshot.record_scan(&result, Vec::as_slice)
        });
        assert_eq!(snapshot.slots.len(), 1);
        assert!(snapshot.error.is_none());
        snapshot.update(3, 3, |_| {});
        assert_eq!(snapshot.generation, 3);
        assert!(snapshot.slots.is_empty());
    }
}
