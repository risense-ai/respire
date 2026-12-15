//! Additive /v1/memories/export JSON export endpoint.
use super::{
    reads,
    registration::{bind, RouteSpec, Verb},
    rest_dispatch::{self, Access},
    transport::{self, invalid},
    writes::write_failure,
    V1Result,
};
use axum::{
    extract::{ConnectInfo, Request, State},
    http::StatusCode,
    response::Response,
    Router,
};
use respire_app::service;
use serde_json::{json, Value};
use std::net::SocketAddr;

pub(super) fn routes(bound: SocketAddr) -> Router {
    bind(
        Router::new(),
        RouteSpec::new(Verb::Get, "/v1/memories/export", "exportMemories"),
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
    let mut query = transport::query(parts.uri.query())?;
    let space = query.remove("space_id");
    if !query.is_empty() {
        return Err(invalid());
    }
    let keys = transport::session_keys(scope.clone()).await?;
    let value = rest_dispatch::submit(scope, Access::Read, move |ctx| {
        reads::with_memory_store(ctx, space, |store, _| {
            let items = service::export_json_from_store(store, &keys).map_err(write_failure)?;
            Ok(json!({
                "exported": items.len(),
                "items": items,
            }))
        })
    })
    .await?;
    transport::json_response(StatusCode::OK, value)
}
