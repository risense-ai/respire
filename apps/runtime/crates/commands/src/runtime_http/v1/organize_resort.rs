//! Additive /v1/organize/resort/{preview,apply} endpoints.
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
use respire_app::{
    input_error::InputError,
    service::{self, ResortOp},
};
use serde::Deserialize;
use std::net::SocketAddr;

#[derive(Clone, Copy)]
enum Mode {
    Preview,
    Apply,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResortRequest {
    ops: Vec<ResortOp>,
    space_id: Option<String>,
}

pub(super) fn routes(bound: SocketAddr) -> Router {
    let mut router = Router::new();
    for (path, id, mode) in [
        (
            "/v1/organize/resort/preview",
            "previewOrganizeResort",
            Mode::Preview,
        ),
        (
            "/v1/organize/resort/apply",
            "applyOrganizeResort",
            Mode::Apply,
        ),
    ] {
        router = bind(
            router,
            RouteSpec::new(Verb::Post, path, id),
            move |State(bound): State<SocketAddr>,
                  ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
                  request: Request| handle(mode, bound, peer, request),
        );
    }
    router.with_state(bound)
}

fn resort_error(err: anyhow::Error) -> Problem {
    if let Some(input) = err.downcast_ref::<InputError>() {
        if input.0.starts_with("prefix is not unique") {
            return memory_intent::conflict("ambiguous_prefix", "Prefix matches multiple memories");
        }
        if input.0.starts_with("no such entry") {
            return writes::missing_memory();
        }
        if input.0.contains("cycle") || input.0.contains("cannot parent itself") {
            return memory_intent::conflict("tree_cycle", "Reparenting would create a cycle");
        }
        return Problem::new(StatusCode::BAD_REQUEST, "invalid_parameter", "Invalid resort operation");
    }
    write_failure(err)
}

async fn handle(
    mode: Mode,
    bound: SocketAddr,
    peer: SocketAddr,
    request: Request,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    let scope = transport::authorize(&parts, peer, bound).await?;
    if parts.uri.query().is_some() {
        return Err(invalid());
    }
    let input: ResortRequest = transport::json(body, 65_536).await?;
    if input.ops.is_empty()
        || input
            .ops
            .iter()
            .any(|op| op.id.trim().is_empty() || op.parent.trim().is_empty())
    {
        return Err(invalid());
    }
    let space = input.space_id;
    let ops = input.ops;
    let value = match mode {
        Mode::Preview => rest_dispatch::submit(scope, Access::Read, move |ctx| {
            reads::with_memory_store(ctx, space, |store, _| {
                let outcome = service::resort_from_store(store, None, &ops, None)
                    .map_err(resort_error)?;
                serde_json::to_value(outcome).map_err(|err| write_failure(err.into()))
            })
        })
        .await?,
        Mode::Apply => {
            let keys = transport::session_keys(scope.clone()).await?;
            let stamp = crate::util::now_stamp();
            rest_dispatch::submit_memory_write(scope, move |ctx, admission| {
                reads::with_memory_store(ctx, space, |store, _| {
                    service::resort_from_store(store, None, &ops, None).map_err(resort_error)?;
                    if !writes::admit_device_write(ctx, admission) {
                        return Err(transport::unavailable());
                    }
                    let outcome = service::resort_from_store(store, Some(&keys), &ops, Some(&stamp))
                        .map_err(resort_error)?;
                    serde_json::to_value(outcome).map_err(|err| write_failure(err.into()))
                })
            })
            .await?
        }
    };
    transport::json_response(StatusCode::OK, value)
}
