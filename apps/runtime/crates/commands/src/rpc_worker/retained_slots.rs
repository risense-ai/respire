use super::{Ordering, GENERATION};
use respire_spawn::owner_credential::RetainedSlot;
use serde_json::{json, Value};
use std::{io, sync::Mutex};

struct Snapshot {
    generation: usize,
    slots: Vec<RetainedSlot>,
    error: Option<String>,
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
    if generation == GENERATION.load(Ordering::Acquire) {
        if snapshot.generation != generation {
            snapshot.generation = generation;
            snapshot.slots.clear();
            snapshot.error = None;
        }
        edit(&mut snapshot);
    }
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
    update(generation, |snapshot| match &result {
        Ok(report) => {
            snapshot.slots = slots(report).to_vec();
            snapshot.error = None;
        }
        Err(error) => {
            if let Some(report) =
                respire_spawn::owner_credential::ReclaimReport::from_claim_error(error)
            {
                snapshot.slots.clone_from(&report.retained);
            }
            snapshot.error = Some(error.to_string());
        }
    })?;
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
