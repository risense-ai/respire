//! Discovery uses the same identity and profile as the serving Runtime.
use super::{owner_control, transport, V1Result, V1State};
use axum::{
    extract::{ConnectInfo, Request},
    http::StatusCode,
    response::Response,
    Extension,
};
use serde_json::json;
use tokio::sync::Semaphore;

pub(super) static HEALTH_BUDGET: Semaphore = Semaphore::const_new(16);

pub(super) async fn get(
    Extension(state): Extension<V1State>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request,
) -> V1Result<Response> {
    let (parts, _) = request.into_parts();
    let generation = crate::rpc_worker::wire_generation();
    let credential = match transport::require_local_bearer_on(
        &parts, peer, state.bound, &HEALTH_BUDGET,
    ).await {
        Ok(credential) => Some(credential),
        Err(problem) if peer.ip().is_loopback() && problem.body()["code"] == "unauthorized" => None,
        Err(problem) => return Err(problem),
    };
    let value = owner_control::bounded_on(&HEALTH_BUDGET, move || {
        let Some((status, instance)) = crate::rpc_serve::v1_health_identity() else {
            return Err(transport::unavailable());
        };
        let store = crate::rpc_serve::store_state();
        let mut value = json!({"pid": std::process::id(),
            "generation":generation, "store_ready":store.ready()});
        let ready = status == "ready";
        let mut capabilities = capabilities(
            status,
            ready && owner_control::capable(),
            ready && owner_control::dispatch_live()
                && transport::has_live_scope_for(peer.ip().is_loopback(), state.allow_lan),
        );
        let supports_readiness = peer.ip().is_loopback() && status != "starting";
        if supports_readiness {
            capabilities.push("readiness.v1");
            if owner_control::dispatch_live() {
                capabilities.push("library.create.v1");
                capabilities.push("library.migrate.v1");
                capabilities.push("sync.bind.v1");
            }
        }
        value["status"] = json!(status);
        value["instance_id"] = json!(instance);
        value["capabilities"] = json!(capabilities);
        let Some(credential) = credential else {
            return Ok(value);
        };
        value["inference"] = crate::rpc_serve::inference_health_status();
        let configured = respire_app::service::data_dir();
        let profile = match configured.canonicalize() {
            Ok(profile) => profile,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && status != "ready" => configured.clone(),
            Err(_) => return Err(transport::unavailable()),
        };
        value["data_dir"] = json!(&profile);
        value["workspace_mode"] = json!(respire_app::service::workspace_mode());
        value["account_id"] = json!(crate::rpc_serve::profile_identity(&profile));
        value["local_total"] = if status == "ready" && value["store_ready"] == true {
            let path = respire_app::service::database_path(&configured).map_err(|_| transport::unavailable())?;
            local_total(&path)?
        } else { serde_json::Value::Null };
        if supports_readiness && matches!(credential, transport::AuthCred::LocalBearer(_)) {
            if crate::rpc_serve::verified_health_profile().as_ref() != Some(&profile) {
                return Err(transport::unavailable());
            }
            if !transport::bearer_is_current(&credential) {
                return Err(transport::unauthorized());
            }
            let disabled = respire_app::service::off_mode() || crate::host_hooks::background_paused();
            let _scope = crate::rpc_serve::SCOPE_EXECUTION.try_read().map_err(|_| transport::unavailable())?;
            if generation != crate::rpc_worker::wire_generation()
                || store != crate::rpc_serve::store_state()
                || crate::rpc_serve::v1_health_identity() != Some((status, instance))
            {
                return Err(transport::unavailable());
            }
            let sync = if !disabled && store == crate::rpc_serve::StoreState::Structured {
                respire_app::auth::sync_readiness(&profile).unwrap_or("unavailable")
            } else {
                "unavailable"
            };
            value["readiness"] = readiness(store, disabled, sync);
        }
        Ok(value)
    }).await?;
    transport::json_response(StatusCode::OK, value)
}

fn readiness(store: crate::rpc_serve::StoreState, disabled: bool, sync: &str) -> serde_json::Value {
    use crate::rpc_serve::StoreState;
    let (local, migration) = match store {
        // Maintenance blocks dispatch and sync, not the verified open library.
        // Keep this projection consistent with store_ready during host handoff.
        StoreState::Structured => ("ready", "none"),
        _ if disabled => ("unavailable", "unknown"),
        StoreState::Unavailable => ("unavailable", "unknown"),
        StoreState::Uninitialized => ("uninitialized", "unknown"),
        StoreState::LockedLegacy => ("locked", "required"),
    };
    json!({"local": local, "migration": migration, "sync": sync})
}

fn local_total(path: &std::path::Path) -> V1Result<serde_json::Value> {
    Ok(respire_app::transport::local::cached_status_snapshot(path)
        .map(|snapshot| json!(snapshot.local_total)).unwrap_or(serde_json::Value::Null))
}

#[cfg(test)]
mod contention_tests {
    use super::*;

    #[test]
    fn structured_readiness_stays_consistent_during_host_maintenance() {
        use crate::rpc_serve::StoreState;
        for disabled in [false, true] {
            let state = readiness(StoreState::Structured, disabled, "unavailable");
            assert_eq!(state, json!({"local":"ready", "migration":"none", "sync":"unavailable"}));
        }
        for store in [StoreState::Unavailable, StoreState::Uninitialized, StoreState::LockedLegacy] {
            assert_eq!(readiness(store, true, "unavailable")["local"], "unavailable");
        }
    }

    #[test]
    fn missing_snapshot_is_unknown_without_opening_sqlite() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("onememory.db");
        let start = std::time::Instant::now();
        assert_eq!(local_total(&path)?, serde_json::Value::Null);
        assert!(start.elapsed() < std::time::Duration::from_millis(500));
        assert!(!path.exists());
        let corrupt = directory.path().join("corrupt.db");
        std::fs::write(&corrupt, b"invalid SQLite database")?;
        assert_eq!(local_total(&corrupt)?, serde_json::Value::Null);
        Ok(())
    }
}

pub(super) fn capabilities(status: &str, scoped_auth: bool, dispatch_live: bool) -> Vec<&'static str> {
    if status != "ready" {
        return Vec::new();
    }
    let mut flags = Vec::new();
    if dispatch_live {
        flags.extend([
            "openapi.v1", "backups.v1", "sse.operations.v1", "model.catalog.v2",
            "memories.v1.extended", "memories.v1.lifecycle", "diary.fragments.v1", "query_log.mark.v1",
            "agent_config.v1", "models.progress.v1", "mcp.policy_headers.v1", "capabilities.v1.read", "diagnostics.v1",
            "materials.v1", "memories.v1.export", "memories.v1.share", "memories.v1.share.import", "models.v1.active_probe", "models.v1.engine", "index.v1.rebuild", "organize.v1.analysis", "organize.v1.classify", "organize.v1.plan", "organize.v1.resort", "sessions.v1.import_apply", "sessions.v1.import_preview", "sessions.v1.import_targets", "memories.create_dedup_gate.v1",
        ]);
    }
    if scoped_auth {
        flags.push("auth.handshake.v1");
        if dispatch_live {
            flags.push("grants.v1.create");
        }
    }
    flags
}
