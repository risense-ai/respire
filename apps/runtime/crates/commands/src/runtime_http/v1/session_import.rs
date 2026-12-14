//! Additive /v1/sessions/import/targets endpoint.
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
    bind(
        Router::new(),
        RouteSpec::new(Verb::Get, "/v1/sessions/import/targets", "listSessionImportTargets"),
        get,
    )
    .with_state(bound)
}

async fn get(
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
