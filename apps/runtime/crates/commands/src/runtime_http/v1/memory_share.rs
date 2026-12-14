//! Additive /v1/memories/share subtree export endpoint.
use super::{
    reads,
    registration::{bind, RouteSpec, Verb},
    rest_dispatch::{self, Access},
    transport::{self, invalid},
    writes::{self, memory_intent, write_failure},
    Problem, V1Result,
};
use axum::{
    extract::{ConnectInfo, Request, State},
    http::StatusCode,
    response::Response,
    Router,
};
use respire_app::{input_error::InputError, service};
use serde_json::{json, Value};
use std::net::SocketAddr;

pub(super) fn routes(bound: SocketAddr) -> Router {
    bind(
        Router::new(),
        RouteSpec::new(Verb::Get, "/v1/memories/share", "shareMemorySubtree"),
        get,
    )
    .with_state(bound)
}

fn share_error(err: anyhow::Error) -> Problem {
    if let Some(input) = err.downcast_ref::<InputError>() {
        if input.0.starts_with("prefix is not unique") {
            return memory_intent::conflict("ambiguous_prefix", "Prefix matches multiple memories");
        }
        return writes::missing_memory();
    }
    write_failure(err)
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
    let root = query
        .remove("root")
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .ok_or_else(invalid)?;
    if !query.is_empty() {
        return Err(invalid());
    }
    let keys = transport::session_keys(scope.clone()).await?;
    let value = rest_dispatch::submit(scope, Access::Read, move |ctx| {
        reads::with_memory_store(ctx, space, |store, _| {
            let (payload, encoded) = service::export_subtree_payload_from_store(store, &keys, &root)
                .map_err(share_error)?;
            let prompt = respire_app::share::build_prompt(&payload, &encoded);
            Ok(json!({
                "root": payload.root_title,
                "count": payload.items.len(),
                "chars": payload.total_chars(),
                "prompt_chars": prompt.chars().count(),
                "prompt": prompt,
                "payload": encoded,
            }))
        })
    })
    .await?;
    transport::json_response(StatusCode::OK, value)
}
