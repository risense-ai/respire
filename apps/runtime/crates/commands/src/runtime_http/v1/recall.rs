use super::{
    registration::{bind, RouteSpec, Verb},
    rest_dispatch,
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
    MemoryEntry, MemoryQuery,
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
    let log_text = query.text.clone();
    let log_project = query.project.clone().unwrap_or_default();
    let (mut hits, ids, scores, log_space) = rest_dispatch::submit_recall(scope.clone(), move |ctx| {
        let effective_space = ctx.memory_space(input.space_id.clone())?;
        ctx.with_memory_store(input.space_id, |store, device_local| {
            let (hits, related) = rank(
                &ctx.library, &ctx.scope.account, store, &query, device_local, include_related,
            )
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
        let request_id = super::recall_dispatch::submit_recall_query_log(scope, move |ctx| {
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
    }
    transport::json_response(StatusCode::OK, hits)
}

fn rank(
    library: &respire_app::auth::RuntimeLibrary<'_>,
    account: &str,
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
        library
            .with_recall_review(store, account, |review, source| {
                if source.entries().next().is_none() {
                    return Ok((Vec::new(), json!([])));
                }
                // The ordinary worker owns only the serving profile. Never
                // send it work from a separately locked device-local space.
                if !device_local && source.pending() > 0 {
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
                    let (items, ..) = crate::recall_select::recall(
                        source,
                        &embedder,
                        query,
                        store,
                        None,
                        None,
                        Some("auto"),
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

#[test]
fn http_rank_reuses_authorized_source_across_readers() -> anyhow::Result<()> {
    use respire_app::transport::local::LocalStore;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("http-recall.db");
    let store = LocalStore::create_preview(&path)?;
    let root = dir.path().canonicalize()?;
    store.install_store_scope(&respire_app::transport::local::StoreScope {
        installation: root.clone(),
        profile: root,
        database: path.canonicalize()?,
        generation: uuid::Uuid::new_v4().to_string(),
        space: "http".into(),
        owner: "alice".into(),
    }, None)?;
    let entry: MemoryEntry = serde_json::from_value(json!({
        "id":"owned","kind":"Context","tags":[],"title":"quartzneedle","content":"quartzneedle",
        "user":"alice","computer":"test","project":"","parent_id":"","emotion":0,
        "importance":"important","created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:00:00Z"
    }))?;
    store.put_record(&respire_app::memory::model::LocalRecord::from_entry(&entry, "alice"))?;
    let query = MemoryQuery::new("quartzneedle");
    let vault = respire_app::auth::ModelSwitchVault::from_session(respire_app::SessionKeys::from_urk([7; 32])?);
    vault.with_library("alice", dir.path(), |library| -> anyhow::Result<()> {
        let (cold, _) = rank(&library, "alice", &store, &query, true, true)?;
        assert_eq!(cold[0].1.id, entry.id);
        let review = respire_app::review::ReviewService::new(&store, "alice")?;
        let first = review.recall_source()?;
        let reader = LocalStore::open_preview(&path)?;
        let (warm, _) = rank(&library, "alice", &reader, &query, true, true)?;
        assert_eq!(warm[0].1.content, entry.content);
        assert!(std::sync::Arc::ptr_eq(&first, &review.recall_source()?));
        store.forget_memory_exact(&entry.id)?;
        assert!(rank(&library, "alice", &reader, &query, true, true)?.0.is_empty());
        Ok(())
    })
}
