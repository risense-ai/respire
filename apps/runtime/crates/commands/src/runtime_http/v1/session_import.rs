//! Additive /v1/sessions/import/* endpoints.
use super::{
    registration::{bind, RouteSpec, Verb},
    rest_dispatch::{self, Access},
    transport::{self, invalid},
    V1Result,
};
use axum::{
    extract::{ConnectInfo, Request, State},
    http::StatusCode,
    response::Response,
    Router,
};
use serde_json::{json, Value};
use std::net::SocketAddr;

pub(super) fn routes(bound: SocketAddr) -> Router {
    let targets = bind(
        Router::new(),
        RouteSpec::new(Verb::Get, "/v1/sessions/import/targets", "listSessionImportTargets"),
        get_targets,
    );
    bind(
        targets,
        RouteSpec::new(Verb::Get, "/v1/sessions/import/preview", "previewSessionImport"),
        get_preview,
    )
    .with_state(bound)
}

async fn get_targets(
    State(bound): State<SocketAddr>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    let scope = transport::authorize(&parts, peer, bound).await?;
    transport::json_optional::<Value>(body, 0).await?;
    if parts.uri.query().is_some() {
        return Err(invalid());
    }
    let value = rest_dispatch::submit(scope, Access::Read, move |_| {
        let sources = respire_app::session_import::source_list();
        let installed = sources.iter().filter(|source| source.installed).count();
        let targets: Vec<Value> = sources
            .iter()
            .map(|source| {
                json!({
                    "id": source.id,
                    "name": source.name,
                    "installed": source.installed,
                    "roots": source.roots.iter().map(|path| path.display().to_string()).collect::<Vec<_>>(),
                })
            })
            .collect();
        Ok(json!({
            "count": sources.len(),
            "installed": installed,
            "targets": targets,
        }))
    })
    .await?;
    transport::json_response(StatusCode::OK, value)
}

async fn get_preview(
    State(bound): State<SocketAddr>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    let scope = transport::authorize(&parts, peer, bound).await?;
    transport::json_optional::<Value>(body, 0).await?;
    let mut query = transport::query(parts.uri.query())?;
    let id = query.remove("id");
    let since = query.remove("since");
    let cwd = query.remove("cwd");
    let model = query.remove("model");
    let limit = match query.remove("limit") {
        None => 200,
        Some(raw) => raw
            .parse::<usize>()
            .ok()
            .filter(|v| (1..=2000).contains(v))
            .ok_or_else(invalid)?,
    };
    if !query.is_empty() {
        return Err(invalid());
    }
    rest_dispatch::submit(scope, Access::Read, |_| Ok(())).await?;
    let summary = tokio::task::spawn_blocking(move || {
        respire_app::session_import::scan_sessions(
            id.as_deref(),
            since.as_deref(),
            cwd.as_deref(),
            model.as_deref(),
            limit,
            None,
            false,
            false,
            |_| {},
        )
    })
    .await
    .map_err(|_| transport::unavailable())?
    .map_err(|_| invalid())?;
    let value = json!({
        "scanned": summary.scanned,
        "pending": summary.pending.len(),
        "skipped_imported": summary.skipped_imported,
        "deferred_by_limit": summary.deferred_by_limit,
        "by_platform": summary.by_platform.iter().map(|(pid, count)| json!({"id": pid, "count": count})).collect::<Vec<_>>(),
        "sessions": summary.pending.iter().map(|session| session.to_json()).collect::<Vec<_>>(),
    });
    transport::json_response(StatusCode::OK, value)
}
