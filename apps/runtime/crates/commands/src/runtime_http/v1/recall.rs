use super::{
    registration::{bind, RouteSpec, Verb},
    rest_dispatch::{self, Access},
    recall_dispatch::RecallContext,
    transport, V1Result,
};
use axum::{
    extract::{ConnectInfo, Request, State},
    http::StatusCode,
    response::Response,
    Router,
};
use respire_app::{
    core_sdk::profiles,
    memory::bge::BgeEmbedder,
    MemoryEntry, MemoryQuery, SessionKeys,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::net::SocketAddr;

pub(super) fn routes(bound: SocketAddr) -> Router {
    bind(
        Router::new(),
        RouteSpec::new(Verb::Post, "/v1/memories/recall", "recallMemories"),
        handle,
    )
    .method_not_allowed_fallback(super::method_not_allowed)
    .with_state(bound)
}

#[derive(Deserialize)]
struct Recall {
    query: String,
    space_id: Option<String>,
    top_k: Option<usize>,
    r#type: Option<String>,
    project: Option<String>,
    related: Option<bool>,
}

async fn handle(
    State(bound): State<SocketAddr>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    let scope = transport::authorize(&parts, peer, bound).await?;
    if parts.uri.query().is_some() {
        return Err(transport::invalid());
    }
    let input = transport::json::<Recall>(body, super::super::MAX_BODY as usize).await?;
    let limit = input.top_k.unwrap_or(10);
    if input.query.trim().is_empty() || !(1..=100).contains(&limit) {
        return Err(transport::invalid());
    }
    let mut query = MemoryQuery::new(&input.query).limit(limit);
    if let Some(kind) = input.r#type {
        query.kind =
            Some(respire_app::memory::Kind::try_from_str(&kind).ok_or_else(transport::invalid)?);
    }
    query.project = input.project;
    let include_related = input.related.unwrap_or(true);
    let keys = transport::session_keys(scope.clone()).await?;
    let log_text = query.text.clone();
    let log_project = query.project.clone().unwrap_or_default();
    let (mut hits, ids, scores, log_space) = rest_dispatch::submit_recall(scope.clone(), move |ctx| {
        let effective_space = ctx.memory_space(input.space_id.clone())?;
        ctx.with_memory_store(input.space_id, |store, device_local| {
            let (hits, related) = rank(ctx, &keys, store, &query, device_local, include_related)
                .map_err(super::writes::write_failure)?;
            let items = hits.iter().map(|(score, entry)| {
                let memory = super::writes::memory_fields::item(entry)?;
                let mut hit = json!({"score":score});
                if let Some(evidence) = memory.get("evidence") {
                    hit["evidence"] = evidence.clone();
                }
                hit["memory"] = memory;
                Ok(hit)
            }).collect::<V1Result<Vec<_>>>()?;
            let hook_events = crate::hooks::EventScope::begin();
            let hook_hits: Vec<(String, f32)> = hits
                .iter()
                .map(|(score, entry)| (entry.id.clone(), *score))
                .collect();
            crate::hooks::record(
                crate::hooks::HookEvent::PostRecall,
                crate::hooks::recall_payload(
                    &query.text,
                    query.project.as_deref().unwrap_or(""),
                    &hook_hits,
                ),
            );
            let recorded_events = hook_events.finish();
            let ids: Vec<_> = hits.iter().map(|(_, entry)| entry.id.clone()).collect();
            let scores: Vec<_> = hits.iter().map(|(score, _)| *score).collect();
            Ok((json!({"hits":items,"related":related,"request_id":null,"host_plugin_events":recorded_events}), ids, scores, effective_space))
        })
    })
    .await?;
    if respire_app::service::workspace_mode() == "normal" {
        let request_id = rest_dispatch::submit(scope.clone(), Access::Read, move |ctx| {
            if respire_app::service::workspace_mode() != "normal" {
                return Ok(None);
            }
            super::reads::with_memory_store(ctx, Some(log_space), |store, _| {
                let id = uuid::Uuid::new_v4().to_string();
                store.log_query_request(&id, &log_text, &log_project, "", &ids, &scores)
                    .map_err(super::writes::write_failure)?;
                Ok(Some(id))
            })
        }).await?;
        hits["request_id"] = json!(request_id);
    } else {
        super::owner_control::bounded_blocking(move || transport::with_scope(&scope, || Ok(()))).await?;
    }
    transport::json_response(StatusCode::OK, hits)
}

fn rank(
    ctx: &RecallContext<'_>,
    keys: &SessionKeys,
    store: &respire_app::transport::local::LocalStore,
    query: &MemoryQuery,
    device_local: bool,
    include_related: bool,
) -> anyhow::Result<(Vec<(f32, MemoryEntry)>, Value)> {
    let selection = store.active_selection()?;
    let run = || {
        anyhow::ensure!(
            profiles::current()?.is_none_or(|selection| {
                matches!(selection.backend_profile.backend.as_str(), "onnx" | "mlx")
            }),
            "recall requires a local embedding backend"
        );
        ctx.library
            .with_recall_review(store, &ctx.scope.account, |review, source| {
                if source.entries().next().is_none() {
                    return Ok((Vec::new(), json!([])));
                }
                // The ordinary worker owns only the serving profile. Never
                // send it work from a separately locked device-local space.
                if !device_local
                    && source
                        .memories()
                        .iter()
                        .any(|row| !row.deleted && row.local_artifact.is_empty())
                {
                    crate::rpc_worker::kick_index();
                }
                let embedder = BgeEmbedder::load_model(&store.retrieval_model()?)?;
                let hits: Vec<(f32, MemoryEntry)> = if source.has_metadata() {
                    crate::recall_select::require_metadata(false, None)?;
                    let (items, ..) = crate::recall_select::recall_metadata(
                        review,
                        source,
                        &embedder,
                        query,
                        store,
                        None,
                        None,
                        "auto",
                        Some("fast"),
                    )?;
                    items
                        .into_iter()
                        .map(|item| (item.score, item.entry))
                        .collect()
                } else {
                    let active_rows: Vec<_> = source
                        .memories()
                        .iter()
                        .filter(|row| !row.deleted)
                        .cloned()
                        .collect();
                    let (items, ..) = crate::recall_select::recall_with_mode(
                        keys,
                        &embedder,
                        &active_rows,
                        query,
                        store,
                        None,
                        None,
                        Some("auto"),
                        "fast",
                    )?;
                    items
                        .into_iter()
                        .map(|item| (item.score, item.entry))
                        .collect()
                };
                let related = if include_related && !hits.is_empty() {
                    let ids: Vec<_> = hits.iter().map(|(_, entry)| entry.id.clone()).collect();
                    let payload = respire_app::core_sdk::execute::<Value>(
                        "related_business",
                        json!({
                            "model": store.retrieval_model()?,
                            "snapshots": source.snapshots(),
                            "query": query,
                            "ids": ids,
                            "pairs": store.recall_pairs(&ids)?,
                        }),
                    )?;
                    payload["related"].clone()
                } else {
                    json!([])
                };
                Ok((hits, related))
            })
    };
    profiles::scoped(selection, run)
}
