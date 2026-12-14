//! Additive /v1/organize/classify/plan preview endpoint.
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
use respire_app::MemoryTransport;
use serde_json::{json, Value};
use std::net::SocketAddr;

pub(super) fn routes(bound: SocketAddr) -> Router {
    bind(
        Router::new(),
        RouteSpec::new(Verb::Get, "/v1/organize/classify/plan", "getOrganizeClassifyPlan"),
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
    let value = rest_dispatch::submit(scope, Access::Read, move |ctx| {
        reads::with_memory_store(ctx, space, |store, _| {
            let memories = store.all(false).map_err(write_failure)?;
            let result = crate::classify::execute(
                &memories,
                None,
                json!({
                    "mode": "preview", "limit": 50, "all": false, "root": null,
                    "max_chars": 600, "min_confidence": 0.5, "dry_run": false,
                    "samples": 5, "batch": 12, "tree_depth": 2,
                    "min_kids": 3, "segments": 0, "rounds": 5,
                }),
            )
            .map_err(write_failure)?;
            let ops: Vec<Value> = result
                .actions
                .iter()
                .map(|action| json!({"id": action.id, "parent": action.parent_id}))
                .collect();
            Ok(json!({
                "mode": "preview",
                "dry_run": false,
                "ops": ops,
                "warnings": result.warnings,
                "applied": 0,
                "summary": result.summary,
            }))
        })
    })
    .await?;
    transport::json_response(StatusCode::OK, value)
}
