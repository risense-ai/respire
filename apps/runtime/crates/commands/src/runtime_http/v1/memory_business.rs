//! Candidate selection and atomic merge use the existing application services.
use super::super::{
    reads,
    registration::{bind, RouteSpec, Verb},
    rest_dispatch::{self, LibraryContext},
    transport, V1Result,
};
use super::{memory_fields, memory_intent::WriteIntent, Create};
use axum::{
    extract::{ConnectInfo, Request, State},
    http::StatusCode,
    response::Response,
    Router,
};
use respire_app::{memory::Kind, service, MemoryTransport};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::net::SocketAddr;

#[path = "memory_merge.rs"]
mod memory_merge;

pub(super) fn routes() -> Router<SocketAddr> {
    let router = bind(
        Router::new(),
        RouteSpec::new(Verb::Post, "/v1/memories/candidates", "getMemoryCandidates"),
        candidates,
    );
    let router = bind(
        router,
        RouteSpec::new(Verb::Post, "/v1/memories/merge", "mergeMemories"),
        merge,
    );
    bind(
        router,
        RouteSpec::new(
            Verb::Post,
            "/v1/memories/{memoryId}/retitle",
            "retitleMemory",
        ),
        super::update,
    )
}

#[derive(Deserialize)]
struct Candidates {
    content: String,
    space_id: Option<String>,
}

async fn candidates(
    State(bound): State<SocketAddr>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    let scope = transport::authorize(&parts, peer, bound).await?;
    if parts.uri.query().is_some() {
        return Err(transport::invalid());
    }
    let input: Candidates = transport::json(body, super::super::super::MAX_BODY as usize).await?;
    if input.content.trim().is_empty() {
        return Err(transport::invalid());
    }
    let keys = transport::session_keys(scope.clone()).await?;
    let value = rest_dispatch::submit_recall(scope, move |ctx| {
        reads::with_memory_store(ctx, input.space_id, |store, _| {
            let all = store.all(false).map_err(super::write_failure)?;
            if all.is_empty() { return Ok(json!({"merge":[],"parent":[]})); }
            service::require_candidates_ready(store, &all).map_err(super::write_failure)?;
            respire_app::core_sdk::execute::<Value>("candidate_report", json!({
                "model":store.retrieval_model().map_err(super::write_failure)?,
                "snapshots":respire_app::memory::engine::snapshots(&keys, &all).map_err(super::write_failure)?,
                "content":input.content,
            })).map_err(super::write_failure)
        })
    }).await?;
    transport::json_response(StatusCode::OK, value)
}

#[derive(Deserialize, Serialize)]
struct Merge {
    ids: Vec<String>,
    #[serde(flatten)]
    create: Create,
}

async fn merge(
    State(bound): State<SocketAddr>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    let scope = transport::authorize(&parts, peer, bound).await?;
    if parts.uri.query().is_some() {
        return Err(transport::invalid());
    }
    let input: Merge = transport::json(body, super::super::super::MAX_BODY as usize).await?;
    if input.ids.is_empty() {
        return Err(transport::invalid());
    }
    super::validate_fields(Some(&input.create.content), &input.create.tags)?;
    let intent = WriteIntent::new(
        &input.create.intent,
        "merge",
        serde_json::to_value(&input).map_err(|_| transport::invalid())?,
    )?;
    let keys = transport::session_keys(scope.clone()).await?;
    let value = rest_dispatch::submit_memory_create(scope, move |ctx, admission| {
        let ids = input.ids;
        let input = input.create;
        memory_fields::check_scope(
            ctx,
            input.space_id.clone(),
            input.intent.expected_scope.as_ref(),
        )?;
        reads::with_memory_store(ctx, input.space_id, |store, local| {
            if let Some(receipt) = intent.replay(store)? {
                return replay(ctx, admission, receipt);
            }
            // Resolve is an explicit endpoint; merge accepts exact IDs only.
            for id in &ids {
                if store
                    .active_memory_exact(id)
                    .map_err(super::write_failure)?
                    .is_none()
                {
                    return Err(super::missing_memory());
                }
            }
            if let Some(parent) = input.parent_id.as_deref().filter(|p| !p.is_empty()) {
                if store
                    .active_memory_exact(parent)
                    .map_err(super::write_failure)?
                    .is_none()
                {
                    return Err(super::missing_memory());
                }
            }
            let mut entry = super::new_entry(
                ctx.scope.account.clone(),
                input
                    .title
                    .unwrap_or_else(|| service::derive_title(&input.content)),
                input.content,
            );
            let sources = ids
                .iter()
                .map(|id| {
                    ctx.library
                        .memory_exact(store, id)
                        .map_err(super::write_failure)?
                        .ok_or_else(super::missing_memory)
                })
                .collect::<V1Result<Vec<_>>>()?;
            input.fields.inherit(&mut entry, &sources)?;
            entry.kind = match input.category.as_deref() {
                Some(kind) => Kind::try_from_str(kind).ok_or_else(transport::invalid)?,
                None => {
                    ctx.library
                        .memory_exact(store, &ids[0])
                        .map_err(super::write_failure)?
                        .ok_or_else(super::missing_memory)?
                        .kind
                }
            };
            entry.tags = input.tags;
            let patch = input.fields.metadata_patch()?;
            input.fields.apply(&mut entry)?;
            let mut item = memory_merge::commit(
                &keys,
                store,
                &mut entry,
                &ids,
                input.parent_id.as_deref().unwrap_or_default(),
                false,
                patch.as_ref(),
                |entry, record_revision| {
                    memory_fields::validate_links(ctx, store, entry)?;
                    anyhow::ensure!(
                        super::admit_device_write(ctx, admission),
                        "memory commit was not admitted"
                    );
                    let item = memory_fields::item_with_revision(entry, record_revision);
                    intent.save(store, &item)?;
                    Ok(item)
                },
            )
            .map_err(super::write_failure)?;
            if !local {
                super::notify();
            }
            item["operation_id"] = json!(intent.id);
            Ok(item)
        })
    })
    .await?;
    transport::json_response(StatusCode::CREATED, value)
}

pub(super) fn replay(
    ctx: &LibraryContext<'_>,
    admission: &rest_dispatch::Admission,
    receipt: Value,
) -> V1Result<Value> {
    let mut snapshot: respire_app::StoredMemory =
        serde_json::from_value(receipt["snapshot"].clone())
            .map_err(|_| transport::unavailable())?;
    snapshot.local_parent_id = receipt["parent_id"]
        .as_str()
        .ok_or_else(transport::unavailable)?
        .to_owned();
    let entry = ctx
        .library
        .open_memory(&snapshot)
        .map_err(super::write_failure)?;
    let mut item = memory_fields::item(&entry)?;
    item["operation_id"] = receipt["operation_id"].clone();
    if !super::admit_device_write(ctx, admission) {
        return Err(transport::unavailable());
    }
    Ok(item)
}
