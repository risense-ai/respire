//! Last observed catalog counts, refreshed by the serving owner after mutations.
use super::LocalStore;
use anyhow::{Context, Result};
use std::{cell::RefCell, collections::HashMap, path::{Path, PathBuf},
    sync::{atomic::{AtomicBool, AtomicU64, Ordering}, Arc, Mutex}};

static EPOCH: AtomicU64 = AtomicU64::new(1);
static SNAPSHOTS: Mutex<Option<HashMap<PathBuf, StatusSnapshot>>> = Mutex::new(None);
thread_local! { static COMMITTED: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) }; }

#[derive(Clone)]
pub struct StatusSnapshot {
    pub local_total: usize,
    pub local_alive: usize,
    pub max_updated_at: Option<String>,
    pub last_updated_at: Option<String>,
    pub diary_count: u64,
    pub indexed_count: u64,
    pub pending: i64,
    pub captured_unix: u64,
    pub epoch: u64,
}

pub fn status_snapshot_epoch() -> u64 { EPOCH.load(Ordering::Acquire) }
pub fn invalidate_status_snapshot() {
    let mut snapshots = SNAPSHOTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *snapshots = None;
    EPOCH.fetch_add(1, Ordering::AcqRel);
}

fn invalidate_database(path: &Path) {
    let mut snapshots = SNAPSHOTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(snapshots) = snapshots.as_mut() { snapshots.remove(path); }
    EPOCH.fetch_add(1, Ordering::AcqRel);
}

/// Install only on writable connections. PROFILE runs after the committing
/// statement finishes, unlike the pre-commit hook. Neither callback queries SQL.
pub(super) fn observe(connection: &mut rusqlite::Connection) {
    let path = connection.path().and_then(|path| Path::new(path).canonicalize().ok());
    let dirty = Arc::new(AtomicBool::new(false));
    let changed = dirty.clone();
    connection.update_hook(Some(move |_, _: &str, table: &str, _| {
        if matches!(table, "memories" | "core_artifacts" | "meta" | "sync_outbox" | "sync_inbox" | "sync_resolutions") {
            changed.store(true, Ordering::Relaxed);
        }
    }));
    let changed = dirty.clone();
    connection.rollback_hook(Some(move || { changed.store(false, Ordering::Relaxed); }));
    connection.commit_hook(Some(move || {
        if dirty.swap(false, Ordering::Relaxed) {
            if let Some(path) = &path { COMMITTED.with_borrow_mut(|paths| paths.push(path.clone())); }
        }
        false
    }));
    connection.profile(Some(|_, _| {
        COMMITTED.with_borrow_mut(|paths| {
            for path in paths.drain(..) { invalidate_database(&path); }
        });
    }));
}

/// Unknown/stale counts are never replaced with zero or refreshed by a read.
pub fn cached_status_snapshot(path: &Path) -> Option<StatusSnapshot> {
    let path = path.canonicalize().ok()?;
    SNAPSHOTS.lock().ok()?.as_ref()?.get(&path).cloned()
}

fn publish(path: PathBuf, snapshot: StatusSnapshot) -> Result<StatusSnapshot> {
    let mut snapshots = SNAPSHOTS.lock().map_err(|_| anyhow::anyhow!("status snapshot poisoned"))?;
    anyhow::ensure!(snapshot.epoch == status_snapshot_epoch(), "catalog changed during snapshot publication");
    snapshots.get_or_insert_with(HashMap::new).insert(path, snapshot.clone());
    Ok(snapshot)
}

impl LocalStore {
    /// Owner lifecycle/mutation work only; health/status must use the cache.
    pub fn refresh_status_snapshot(&self) -> Result<StatusSnapshot> {
        let path = self.database_path().context("catalog snapshot requires a file-backed store")?.canonicalize()?;
        if let Some(snapshot) = cached_status_snapshot(&path) { return Ok(snapshot); }
        let epoch = status_snapshot_epoch();
        let generation = self.active_generation_key()?;
        self.catalog_counts()?;
        let (local_total, local_alive, max_updated_at) = self.status_summary()?;
        let (_, diary_count, indexed_count, last_updated_at) = self.light_status_counts(&generation)?;
        let (pending, _, _) = self.sync_counts()?;
        anyhow::ensure!(epoch == status_snapshot_epoch(), "catalog changed during snapshot");
        let snapshot = StatusSnapshot { local_total, local_alive, max_updated_at, last_updated_at, diary_count, indexed_count, pending, epoch,
            captured_unix: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() };
        publish(path, snapshot)
    }
}

#[cfg(test)]
mod tests;
