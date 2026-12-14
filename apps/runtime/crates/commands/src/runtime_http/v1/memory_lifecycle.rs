//! Additive /v1/memories/{memoryId}/{restore,purge,promote} lifecycle endpoints.
use super::super::super::{
    reads,
    registration::{bind, RouteSpec, Verb},
    rest_dispatch, transport, Problem, V1Result,
};
use super::super::{admit_device_write, memory_fields, missing_memory, notify, write_failure};
use axum::{
    extract::{ConnectInfo, Request, State},
    http::StatusCode,
    response::Response,
    Router,
};
use respire_app::service;
use serde_json::json;
use std::net::SocketAddr;

pub(super) fn routes() -> Router<SocketAddr> {
    let router = bind(
        Router::new(),
        RouteSpec::new(
            Verb::Post,
            "/v1/memories/{memoryId}/restore",
            "restoreMemory",
        ),
        restore,
    );
    let router = bind(
        router,
        RouteSpec::new(Verb::Post, "/v1/memories/{memoryId}/purge", "purgeMemory"),
        purge,
    );
    bind(
        router,
        RouteSpec::new(
            Verb::Post,
            "/v1/memories/{memoryId}/promote",
            "promoteMemory",
        ),
        promote,
    )
}

async fn authorize_target(
    bound: SocketAddr,
    peer: SocketAddr,
    request: Request,
    suffix: &str,
) -> V1Result<(transport::RestScope, String)> {
    let (parts, body) = request.into_parts();
    let scope = transport::authorize(&parts, peer, bound).await?;
    if parts.uri.query().is_some() {
        return Err(transport::invalid());
    }
    transport::json_optional::<serde_json::Value>(body, 0).await?;
    let path = parts
        .uri
        .path()
        .strip_suffix(suffix)
        .ok_or_else(transport::invalid)?;
    let id = transport::decode(
        path.strip_prefix("/v1/memories/")
            .ok_or_else(transport::invalid)?,
        false,
    )?;
    if id.is_empty() {
        return Err(transport::invalid());
    }
    Ok((scope, id))
}

fn off_problem() -> Problem {
    Problem::new(
        StatusCode::FORBIDDEN,
        "memory_off",
        "Memory service disabled",
    )
}

async fn restore(
    State(bound): State<SocketAddr>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request,
) -> V1Result<Response> {
    let (scope, id) = authorize_target(bound, peer, request, "/restore").await?;
    let keys = transport::session_keys(scope.clone()).await?;
    let value = rest_dispatch::submit_memory_write(scope, move |ctx, admission| {
        reads::with_memory_store(ctx, None, |store, device_local| {
            if service::off_mode() {
                return Err(off_problem());
            }
            let Some(stored) = store.memory_exact(&id).map_err(write_failure)? else {
                return Err(missing_memory());
            };
            if stored.deleted && stored.ciphertext.is_empty() {
                return Err(missing_memory());
            }
            if !stored.deleted {
                return Ok(json!({"id": id, "restored": true}));
            }
            let mut entry = ctx.library.open_memory(&stored).map_err(write_failure)?;
            store
                .write_transaction(|| {
                    entry.updated_at = store.edit_stamp(&id)?;
                    entry.modified_by = service::device_tag();
                    memory_fields::commit(&keys, store, &entry, None, || {
                        admit_device_write(ctx, admission)
                    })
                })
                .map_err(write_failure)?;
            if !device_local {
                notify();
            }
            Ok(json!({"id": id, "restored": true}))
        })
    })
    .await?;
    transport::json_response(StatusCode::OK, value)
}

async fn purge(
    State(bound): State<SocketAddr>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request,
) -> V1Result<Response> {
    let (scope, id) = authorize_target(bound, peer, request, "/purge").await?;
    let value = rest_dispatch::submit_memory_write(scope, move |ctx, admission| {
        reads::with_memory_store(ctx, None, |store, device_local| {
            if service::off_mode() {
                return Err(off_problem());
            }
            if store.memory_exact(&id).map_err(write_failure)?.is_none() {
                return Err(missing_memory());
            }
            if device_local && !admit_device_write(ctx, admission) {
                return Err(if ctx.scope.bearer_is_current() {
                    transport::unavailable()
                } else {
                    transport::unauthorized()
                });
            }
            if !store.purge_memory_exact(&id).map_err(write_failure)? {
                return Err(missing_memory());
            }
            if !device_local {
                notify();
            }
            Ok(json!({"id": id, "purged": true}))
        })
    })
    .await?;
    transport::json_response(StatusCode::OK, value)
}

async fn promote(
    State(bound): State<SocketAddr>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request,
) -> V1Result<Response> {
    let (scope, id) = authorize_target(bound, peer, request, "/promote").await?;
    let keys = transport::session_keys(scope.clone()).await?;
    let value = rest_dispatch::submit_memory_write(scope, move |ctx, admission| {
        reads::with_memory_store(ctx, None, |store, device_local| {
            if service::off_mode() {
                return Err(off_problem());
            }
            let Some(me) = store.memory_exact(&id).map_err(write_failure)? else {
                return Err(missing_memory());
            };
            if me.deleted || me.local_parent_id.is_empty() {
                return Ok(json!({
                    "id": id,
                    "new_parent": "",
                    "changed": false,
                    "reason": "already_root_or_deleted"
                }));
            }
            let grandparent = store
                .active_memory_exact(&me.local_parent_id)
                .map_err(write_failure)?
                .map(|p| p.local_parent_id)
                .unwrap_or_default();
            if device_local && !admit_device_write(ctx, admission) {
                return Err(if ctx.scope.bearer_is_current() {
                    transport::unavailable()
                } else {
                    transport::unauthorized()
                });
            }
            service::reparent_exact(&keys, store, &me, &grandparent).map_err(write_failure)?;
            if !device_local {
                notify();
            }
            Ok(json!({
                "id": id,
                "new_parent": grandparent,
                "changed": true
            }))
        })
    })
    .await?;
    transport::json_response(StatusCode::OK, value)
}
