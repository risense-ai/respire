//! Read-only /v1/organize/{duplicates,tree-cure} analysis endpoints.
use super::{
    reads,
    registration::{bind, RouteSpec, Verb},
    rest_dispatch::{self, Access},
    transport::{self, invalid},
    writes::write_failure,
    Problem, V1Result,
};
use axum::{
    extract::{ConnectInfo, Request, State},
    http::StatusCode,
    response::Response,
    Router,
};
use respire_app::{core_sdk, memory::defrag, service, MemoryTransport};
use serde_json::{json, Value};
use std::net::SocketAddr;

#[derive(Clone, Copy)]
enum Analysis {
    Duplicates,
    TreeCure,
}

pub(super) fn routes(bound: SocketAddr) -> Router {
    let router = bind(
        Router::new(),
        RouteSpec::new(Verb::Get, "/v1/organize/duplicates", "getOrganizeDuplicates"),
        move |State(bound): State<SocketAddr>,
              ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
              request: Request| handle(Analysis::Duplicates, bound, peer, request),
    );
    bind(
        router,
        RouteSpec::new(Verb::Get, "/v1/organize/tree-cure", "getOrganizeTreeCure"),
        move |State(bound): State<SocketAddr>,
              ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
              request: Request| handle(Analysis::TreeCure, bound, peer, request),
    )
    .with_state(bound)
}

fn parse_top(raw: Option<String>, default: usize) -> V1Result<usize> {
    let Some(value) = raw else { return Ok(default); };
    let parsed: usize = value.parse().map_err(|_| invalid())?;
    if !(1..=100).contains(&parsed) {
        return Err(invalid());
    }
    Ok(parsed)
}

fn parse_min(raw: Option<String>, default: f32) -> V1Result<f32> {
    let Some(value) = raw else { return Ok(default); };
    let parsed: f64 = value.parse().map_err(|_| invalid())?;
    if !parsed.is_finite() || !(0.0..=1.0).contains(&parsed) {
        return Err(invalid());
    }
    Ok(parsed as f32)
}

fn analysis_error(err: anyhow::Error) -> Problem {
    if err.downcast_ref::<service::IndexPending>().is_some() {
        return Problem::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "index_pending",
            "Retrieval index is pending",
        );
    }
    write_failure(err)
}

async fn handle(
    kind: Analysis,
    bound: SocketAddr,
    peer: SocketAddr,
    request: Request,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    let scope = transport::authorize(&parts, peer, bound).await?;
    transport::json_optional::<Value>(body, 0).await?;
    let mut query = transport::query(parts.uri.query())?;
    let space = query.remove("space_id");
    let top = parse_top(
        query.remove("top"),
        match kind {
            Analysis::Duplicates => 30,
            Analysis::TreeCure => 50,
        },
    )?;
    let min = parse_min(
        query.remove("min"),
        match kind {
            Analysis::Duplicates => 0.60,
            Analysis::TreeCure => 0.50,
        },
    )?;
    if !query.is_empty() {
        return Err(invalid());
    }
    let value = rest_dispatch::submit(scope, Access::Read, move |ctx| {
        reads::with_memory_store(ctx, space, |store, _| {
            let candidates = store.all(false).map_err(write_failure)?;
            match kind {
                Analysis::Duplicates => {
                    let list = service::tree_scope_list(&candidates);
                    if list.is_empty() {
                        return Ok(json!({
                            "total": 0, "roots": 0, "orphans": 0, "max_depth": 0,
                            "clusters": [], "settled": 0
                        }));
                    }
                    service::require_candidates_ready(store, &list).map_err(analysis_error)?;
                    let mut report = defrag::analyze(&list, min).map_err(write_failure)?;
                    report.clusters.truncate(top);
                    serde_json::to_value(&report).map_err(|err| write_failure(err.into()))
                }
                Analysis::TreeCure => {
                    service::require_candidates_ready(store, &candidates).map_err(analysis_error)?;
                    let report: core_sdk::reports::TreeCureReport = core_sdk::execute(
                        "tree_cure",
                        serde_json::json!({
                            "snapshots": core_sdk::metadata_snapshots(&candidates),
                            "top": top,
                            "min": min,
                        }),
                    )
                    .map_err(write_failure)?;
                    serde_json::to_value(&report).map_err(|err| write_failure(err.into()))
                }
            }
        })
    })
    .await?;
    transport::json_response(StatusCode::OK, value)
}
