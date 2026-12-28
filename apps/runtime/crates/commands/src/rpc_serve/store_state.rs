use respire_app::{auth::RuntimeStartup, transport::local::LocalStore};
use std::sync::Mutex;

// One publication for both legacy store_ready and authenticated health.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum StoreState {
    Unavailable,
    Uninitialized,
    LockedLegacy,
    Structured,
}

static STORE: Mutex<StoreState> = Mutex::new(StoreState::Unavailable);

impl StoreState {
    pub(crate) fn publish(self) {
        *STORE.lock().unwrap_or_else(|error| error.into_inner()) = self;
    }

    pub(crate) fn ready(self) -> bool {
        self == Self::Structured
    }
}

pub(crate) fn store_state() -> StoreState {
    *STORE.lock().unwrap_or_else(|error| error.into_inner())
}

pub(crate) fn store_ready() -> bool {
    store_state().ready()
}

pub(super) fn publish(startup: RuntimeStartup) -> Option<LocalStore> {
    match startup {
        RuntimeStartup::Uninitialized => StoreState::Uninitialized.publish(),
        RuntimeStartup::LockedLegacy => StoreState::LockedLegacy.publish(),
        RuntimeStartup::Ready { store, snapshot } => {
            if let Ok(mut slot) = super::SNAPSHOT_BOOT_ID.lock() {
                *slot = snapshot;
            }
            StoreState::Structured.publish();
            return Some(store);
        }
    }
    None
}
