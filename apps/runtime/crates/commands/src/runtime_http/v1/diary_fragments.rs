//! Explicit diary retrieval preserves the application's fragment and budget contract.
use crate::runtime_http::v1::{
    reads,
    registration::{bind, RouteSpec, Verb},
    rest_dispatch, transport, writes, V1Result,
};
use axum::{
    extract::{ConnectInfo, Request, State},
    http::StatusCode,
    response::Response,
    Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeMap, net::SocketAddr};

pub(super) fn routes() -> Router<SocketAddr> {
    let router = bind(
        Router::new(),
        RouteSpec::new(Verb::Get, "/v1/diary/search", "searchDiaryFragments"),
        search,
    );
    let router = bind(
        router,
        RouteSpec::new(Verb::Get, "/v1/diary/fragment", "getDiaryFragment"),
        fragment,
    );
    bind(
        router,
        RouteSpec::new(Verb::Post, "/v1/query-log/mark", "markQueryLog"),
        mark,
    )
}

fn number(query: &mut BTreeMap<String, String>, key: &str, default: usize) -> V1Result<usize> {
    query
        .remove(key)
        .map(|v| v.parse().map_err(|_| transport::invalid()))
        .unwrap_or(Ok(default))
}

async fn search(
    State(bound): State<SocketAddr>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    let scope = transport::authorize(&parts, peer, bound).await?;
    transport::json_optional::<Value>(body, 0).await?;
    let mut query = transport::query(parts.uri.query())?;
    let text = query.remove("query").ok_or_else(transport::invalid)?;
    let limit = number(&mut query, "limit", 5)?;
    let max_chars = number(&mut query, "max_chars", 4000)?;
    let hybrid = match query.remove("mode").as_deref().unwrap_or("hybrid") {
        "hybrid" => true,
        "lexical" => false,
        _ => return Err(transport::invalid()),
    };
    let space = query.remove("space_id");
    if !query.is_empty()
        || text.trim().is_empty()
        || text.chars().count() > 500
        || !(1..=20).contains(&limit)
        || !(512..=12000).contains(&max_chars)
    {
        return Err(transport::invalid());
    }
    let keys = transport::session_keys(scope.clone()).await?;
    let value = rest_dispatch::submit_recall(scope, move |ctx| {
        reads::with_memory_store(ctx, space, |store, local| {
            let result = respire_app::diary::search(store, &keys, &text, limit, max_chars, hybrid)
                .map_err(writes::write_failure)?;
            if !local && result.pending_fragments > 0 {
                respire_app::service::notify_index();
            }
            Ok(result)
        })
    })
    .await?;
    transport::json_response(StatusCode::OK, value)
}

async fn fragment(
    State(bound): State<SocketAddr>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    let scope = transport::authorize(&parts, peer, bound).await?;
    transport::json_optional::<Value>(body, 0).await?;
    let mut query = transport::query(parts.uri.query())?;
    let source = query.remove("source_id").ok_or_else(transport::invalid)?;
    let fragment = query.remove("fragment_id").ok_or_else(transport::invalid)?;
    let neighbors = number(&mut query, "neighbors", 1)?;
    let max_chars = number(&mut query, "max_chars", 4000)?;
    let space = query.remove("space_id");
    if !query.is_empty() || neighbors > 1 || !(512..=12000).contains(&max_chars) {
        return Err(transport::invalid());
    }
    let keys = transport::session_keys(scope.clone()).await?;
    let value = rest_dispatch::submit_recall(scope, move |ctx| {
        reads::with_memory_store(ctx, space, |store, _| {
            respire_app::diary::read_fragment(
                store, &keys, &source, &fragment, neighbors, max_chars,
            )
            .map_err(|error| {
                if error.is::<respire_app::diary::FragmentSourceChanged>() {
                    writes::memory_intent::conflict(
                        "diary_source_changed",
                        "Diary source changed; search again before reading",
                    )
                } else {
                    writes::write_failure(error)
                }
            })
        })
    })
    .await?;
    transport::json_response(StatusCode::OK, value)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Mark {
    request_id: String,
    ids: Vec<String>,
    good: bool,
    source: String,
    space_id: Option<String>,
}

async fn mark(
    State(bound): State<SocketAddr>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    let scope = transport::authorize(&parts, peer, bound).await?;
    if parts.uri.query().is_some() {
        return Err(transport::invalid());
    }
    let input: Mark = transport::json(body, super::super::super::MAX_BODY as usize).await?;
    if uuid::Uuid::parse_str(&input.request_id).is_err()
        || input.ids.is_empty()
        || !matches!(input.source.as_str(), "human" | "model" | "task_outcome")
    {
        return Err(transport::invalid());
    }
    let value = rest_dispatch::submit_memory_write(scope, move |ctx, admission| {
        reads::with_memory_store(ctx, input.space_id, |store, _| {
            if !writes::admit_device_write(ctx, admission) {
                return Err(transport::unavailable());
            }
            let revision = store
                .mark_query_feedback(&input.request_id, &input.ids, input.good, &input.source)
                .map_err(|error| {
                    if error.is::<respire_app::transport::local::QueryFeedbackInputError>() {
                        transport::invalid()
                    } else {
                        writes::write_failure(error)
                    }
                })?;
            Ok(json!({"request_id":input.request_id,"revision":revision}))
        })
    })
    .await?;
    transport::json_response(StatusCode::OK, value)
}
