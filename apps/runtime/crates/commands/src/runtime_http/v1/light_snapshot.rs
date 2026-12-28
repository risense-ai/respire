//! Status readers consume owner-published snapshots; they never enqueue refreshes.
use super::{transport::{self, RestScope}, Problem, V1Result};
use respire_app::{lock::LibraryLock, transport::local::{self, LocalStore, StatusSnapshot}};
use serde_json::{json, Value};
use std::{collections::HashMap, sync::Mutex, time::{Duration, Instant}};

struct Snapshot {
    account: String,
    profile: std::path::PathBuf,
    instance: uuid::Uuid,
    generation: u64,
    vault_epoch: uuid::Uuid,
    epoch: u64,
    active: Option<String>,
    spaces: HashMap<String, Option<StatusSnapshot>>,
    retry_at: Option<Instant>,
    error: Option<String>,
}
static SNAPSHOT: Mutex<Option<Snapshot>> = Mutex::new(None);
static UPDATED: tokio::sync::Notify = tokio::sync::Notify::const_new();

/// Called by the existing owner loop. Only activation or a completed mutation
/// changes the epoch; idle ticks perform no SQLite or Core work.
pub(super) fn refresh(store: Option<&LocalStore>, ownership: &LibraryLock) {
    let Some(store) = store else { clear(); return };
    if !crate::rpc_serve::startup_complete() || !crate::rpc_serve::store_ready()
        || crate::rpc_worker::STOPPING.load(std::sync::atomic::Ordering::Acquire)
    {
        clear();
        return;
    }
    // A structured owner changes through publication, independently of cloud
    // credentials. The read path also verifies the current local receipt.
    let legacy_epoch = if crate::rpc_serve::store_state() == crate::rpc_serve::StoreState::Structured {
        None
    } else {
        let Some(epoch) = respire_app::auth::runtime_session_epoch() else { clear(); return };
        Some(epoch)
    };
    let generation = crate::rpc_worker::wire_generation();
    let epoch = local::status_snapshot_epoch();
    let now = Instant::now();
    if SNAPSHOT.lock().ok().is_some_and(|slot| slot.as_ref().is_some_and(|s|
        s.current(generation, legacy_epoch.unwrap_or(s.vault_epoch), epoch, now))) {
        return;
    }
    let observed = crate::rpc_serve::try_verified_owner_library_scope(|account, profile, instance, generation, vault_epoch, library| {
        let epoch = local::status_snapshot_epoch();
        if !ownership.protects(profile).unwrap_or(false) { return; }
        let mut snapshot = Snapshot { account:account.to_owned(), profile:profile.to_owned(), instance, generation, vault_epoch, epoch,
            active:None, spaces:HashMap::new(), retry_at:None, error:None };
        // Publish counts from the same verified library that supplied the snapshot identity.
        let result = (|| -> anyhow::Result<()> {
            let id = if respire_app::service::main_data_dir().canonicalize()? == profile { "main".to_owned() }
                else {
                    anyhow::ensure!(profile.parent() == Some(respire_app::service::accounts_root().canonicalize()?.as_path()), "profile namespace mismatch");
                    profile.file_name().and_then(|v| v.to_str()).ok_or_else(|| anyhow::anyhow!("profile name unavailable"))?.to_owned()
                };
            snapshot.active = Some(library.active_device_space(ownership)?.unwrap_or(id.clone()));
            snapshot.insert(id, store.refresh_status_snapshot());
            for space in library.list_device_spaces(ownership)? {
                let value = serde_json::to_value(space)?;
                let id = value["id"].as_str().ok_or_else(|| anyhow::anyhow!("space id unavailable"))?;
                let counts = library.with_device_space_store(ownership, id, || true, |store| store.refresh_status_snapshot())
                    .and_then(|result| result.ok_or_else(|| anyhow::anyhow!("local space unavailable"))?);
                snapshot.insert(id.to_owned(), counts);
            }
            anyhow::ensure!(epoch == local::status_snapshot_epoch(), "catalog changed during status publication");
            Ok(())
        })();
        if let Err(error) = result {
            snapshot.active = None;
            snapshot.spaces.clear();
            snapshot.error = Some(error.to_string());
        }
        if snapshot.error.is_some() { snapshot.retry_at = Some(Instant::now() + Duration::from_secs(5)); }
        if let Ok(mut slot) = SNAPSHOT.lock() { *slot = Some(snapshot); UPDATED.notify_waiters(); }
    });
    if matches!(observed, Ok(None)) { clear(); }
}

pub(super) fn clear() { if let Ok(mut slot) = SNAPSHOT.lock() { *slot = None; } }

impl Snapshot {
    fn current(&self, generation: u64, vault_epoch: uuid::Uuid, epoch: u64, now: Instant) -> bool {
        self.generation == generation && self.vault_epoch == vault_epoch && self.epoch == epoch
            && !self.refresh_due(now)
    }

    fn refresh_due(&self, now: Instant) -> bool {
        self.retry_at.is_some_and(|retry| now >= retry)
    }

    fn insert(&mut self, id: String, result: anyhow::Result<StatusSnapshot>) {
        let counts = match result {
            Ok(counts) => Some(counts),
            Err(error) => { self.error = Some(format!("{id}: {error}")); None }
        };
        self.spaces.insert(id, counts);
    }

    fn counts(&self, requested: Option<&str>) -> V1Result<(&str, &StatusSnapshot)> {
        let active = self.active.as_deref().ok_or_else(transport::unavailable)?;
        let id = requested.unwrap_or(active);
        let (id, counts) = self.spaces.get_key_value(id).ok_or_else(|| Problem::new(
            axum::http::StatusCode::NOT_FOUND, "space_not_found", "Space not found"))?;
        Ok((id, counts.as_ref().ok_or_else(transport::unavailable)?))
    }
}

pub(super) async fn read(scope: RestScope, requested: Option<String>, sync: bool) -> V1Result<Value> {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(250);
    loop {
        let updated = UPDATED.notified();
        tokio::pin!(updated);
        updated.as_mut().enable();
        let scope = scope.clone();
        let requested = requested.clone();
        let result = super::owner_control::bounded_blocking(move || read_now(&scope, requested.as_deref(), sync)).await;
        if !result.as_ref().is_err_and(|error| error.body()["code"] == "runtime_unavailable") { return result; }
        if tokio::time::timeout_at(deadline, updated).await.is_err() { return result; }
    }
}

fn read_now(scope: &RestScope, requested: Option<&str>, sync: bool) -> V1Result<Value> {
    crate::rpc_serve::with_verified_owner_scope(|account, profile, instance, generation, vault_epoch| {
        if !scope.matches(account, profile, instance, generation, vault_epoch) { return Err(transport::unauthorized()); }
        let slot = SNAPSHOT.lock().map_err(|_| transport::unavailable())?;
        let snapshot = slot.as_ref().filter(|s| s.account == account && s.profile == profile &&
            s.instance == instance && s.generation == generation && s.vault_epoch == vault_epoch &&
            s.epoch == local::status_snapshot_epoch()).ok_or_else(transport::unavailable)?;
        let (id, counts) = snapshot.counts(requested)?;
        if sync { return Ok(sync_status(id, counts)); }
        Ok(json!({"space_id":id, "local_total":counts.local_total, "memory_count":counts.local_alive,
            "diary_count":counts.diary_count, "indexed_count":counts.indexed_count,
            "last_updated_at":counts.last_updated_at, "snapshot_unix":counts.captured_unix,
            "retrieval_index":crate::rpc_worker::index_status(),
            "model_operation":crate::model_progress::status().map_err(|_| transport::unavailable())?,
            "inference":crate::rpc_serve::inference_health_status()}))
    }).unwrap_or_else(|| Err(transport::unavailable()))
}

fn sync_status(id: &str, counts: &StatusSnapshot) -> Value {
    let live = crate::sync_flow::sync_live();
    let configured = respire_app::sync::remote_configured();
    let offline = super::reads::is_device_local_space(Some(id)) || !configured;
    let state = if offline { "offline" }
        else if crate::rpc_serve::SYNC_RUNNING.load(std::sync::atomic::Ordering::Acquire) { "syncing" }
        else if live.phase == "err" { "error" } else { "idle" };
    json!({"space_id":id, "state":state, "pending_outbox":counts.pending, "snapshot_unix":counts.captured_unix,
        "conflicts":if offline {0} else {live.conflicts}, "remote_alive":if offline {0} else {live.remote_alive},
        "pulled":if offline {0} else {live.pulled}, "pushed":if offline {0} else {live.pushed},
        "error":if offline {""} else {live.error.as_str()}, "remote_configured":configured,
        "autosync":respire_app::service::autosync_enabled(), "server_addr":respire_app::service::server_addr(),
        "sync_scheduler":crate::rpc_serve::sync_scheduler_status()})
}

#[cfg(test)]
#[path = "light_snapshot/tests.rs"]
mod tests;
