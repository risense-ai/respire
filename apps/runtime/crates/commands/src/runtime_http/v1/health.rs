//! Discovery uses the same identity and profile as the serving Runtime.
use super::{owner_control, transport, Problem, V1Result, V1State};
use axum::{
    extract::{ConnectInfo, Request},
    http::StatusCode,
    response::Response,
    Extension,
};
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;

pub(super) static HEALTH_BUDGET: Semaphore = Semaphore::const_new(16);

pub(super) async fn get(
    Extension(state): Extension<V1State>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request,
) -> V1Result<Response> {
    let (parts, _) = request.into_parts();
    let authenticated = match transport::require_local_bearer_on(
        &parts, peer, state.bound, &HEALTH_BUDGET,
    ).await {
        Ok(_) => true,
        Err(problem) if problem.body()["code"] == "unauthorized" => false,
        Err(problem) => return Err(problem),
    };
    let value = owner_control::bounded_on(&HEALTH_BUDGET, move || {
        let Some((status, instance)) = crate::rpc_serve::v1_health_identity() else {
            return Err(transport::unavailable());
        };
        let mut value = json!({"pid": std::process::id(),
            "generation":crate::rpc_worker::wire_generation(),
            "store_ready":crate::rpc_serve::store_ready()});
        let ready = status == "ready";
        let capabilities = capabilities(
            status,
            ready && owner_control::capable(),
            ready && owner_control::dispatch_live()
                && transport::has_live_scope_for(peer.ip().is_loopback(), state.allow_lan),
        );
        value["status"] = json!(status);
        value["instance_id"] = json!(instance);
        value["capabilities"] = json!(capabilities);
        if !authenticated {
            return Ok(value);
        }
        let configured = respire_app::service::data_dir();
        let profile = match configured.canonicalize() {
            Ok(profile) => profile,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && status != "ready" => configured,
            Err(_) => return Err(transport::unavailable()),
        };
        value["data_dir"] = json!(&profile);
        value["workspace_mode"] = json!(respire_app::service::workspace_mode());
        let session = match std::fs::read(profile.join("session.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| Problem::new(StatusCode::SERVICE_UNAVAILABLE, "session_unavailable", "Session unavailable"))?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => json!({}),
            Err(_) => return Err(Problem::new(StatusCode::SERVICE_UNAVAILABLE, "session_unavailable", "Session unavailable")),
        };
        let user = session.get("user").and_then(|v| v.as_str()).filter(|s| !s.is_empty());
        let account = match user {
            Some(user) => Some(hex::encode(Sha256::digest(user.as_bytes()))),
            None => match profile.canonicalize() {
                Ok(path) => Some(hex::encode(Sha256::digest(path.display().to_string().as_bytes()))),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(_) => return Err(transport::unavailable()),
            },
        };
        value["account_id"] = json!(account);
        value["local_total"] = if status == "ready" && value["store_ready"] == true {
            let path = respire_app::service::database_path(&respire_app::service::data_dir()).map_err(|_| transport::unavailable())?;
            local_total(&path)?
        } else { serde_json::Value::Null };
        Ok(value)
    }).await?;
    transport::json_response(StatusCode::OK, value)
}

fn local_total(path: &std::path::Path) -> V1Result<serde_json::Value> {
    let total = respire_app::transport::local::LocalStore::open_read_only_with_timeout(
        path, std::time::Duration::from_millis(20),
    ).and_then(|store| store.catalog_counts().map(|counts| counts.0));
    match total {
        Ok(total) => Ok(json!(total)),
        Err(error) if respire_app::transport::local::is_sqlite_busy(&error) => Ok(serde_json::Value::Null),
        Err(_) => Err(transport::unavailable()),
    }
}

#[cfg(test)]
mod contention_tests {
    use super::*;

    #[test]
    fn only_sqlite_contention_degrades_the_count() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("onememory.db");
        drop(respire_app::transport::local::LocalStore::open(&path)?);
        let writer = rusqlite::Connection::open(&path)?;
        writer.execute_batch("PRAGMA journal_mode=DELETE; BEGIN EXCLUSIVE;")?;
        let start = std::time::Instant::now();
        assert_eq!(local_total(&path)?, serde_json::Value::Null);
        assert!(start.elapsed() < std::time::Duration::from_millis(500));
        writer.execute_batch("ROLLBACK;")?;
        assert!(local_total(&path)?.is_number());
        drop(writer);
        let corrupt = directory.path().join("corrupt.db");
        std::fs::write(&corrupt, b"invalid SQLite database")?;
        assert_eq!(local_total(&corrupt).expect_err("corruption fails closed").body()["code"], "runtime_unavailable");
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
