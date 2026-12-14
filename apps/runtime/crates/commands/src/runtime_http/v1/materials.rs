//! Additive /v1/materials/{book,portrait,tree} writing material read endpoints.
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
use serde_json::Value;
use std::net::SocketAddr;

#[derive(Clone, Copy)]
enum Material {
    Book,
    Portrait,
    Tree,
}

pub(super) fn routes(bound: SocketAddr) -> Router {
    let mut router = Router::new();
    for (path, id, kind) in [
        ("/v1/materials/book", "getBookMaterial", Material::Book),
        (
            "/v1/materials/portrait",
            "getPortraitMaterial",
            Material::Portrait,
        ),
        ("/v1/materials/tree", "getTreeMaterial", Material::Tree),
    ] {
        router = bind(
            router,
            RouteSpec::new(Verb::Get, path, id),
            move |State(bound): State<SocketAddr>,
                  ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
                  request: Request| handle(kind, bound, peer, request),
        );
    }
    router.with_state(bound)
}

fn parse_limit(raw: Option<String>) -> V1Result<usize> {
    let Some(value) = raw else {
        return Ok(10_000);
    };
    let parsed: usize = value.parse().map_err(|_| invalid())?;
    if !(1..=10_000).contains(&parsed) {
        return Err(invalid());
    }
    Ok(parsed)
}

fn parse_root(raw: Option<String>) -> V1Result<String> {
    raw.map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .ok_or_else(invalid)
}

fn material_error(err: anyhow::Error) -> Problem {
    if let Some(input) = err.downcast_ref::<InputError>() {
        if input.0.starts_with("prefix is not unique") {
            return memory_intent::conflict("ambiguous_prefix", "Prefix matches multiple memories");
        }
        return writes::missing_memory();
    }
    write_failure(err)
}

async fn handle(
    kind: Material,
    bound: SocketAddr,
    peer: SocketAddr,
    request: Request,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    let scope = transport::authorize(&parts, peer, bound).await?;
    transport::json_optional::<Value>(body, 0).await?;
    let mut query = transport::query(parts.uri.query())?;
    let space = query.remove("space_id");
    let root = match kind {
        Material::Book | Material::Tree => Some(parse_root(query.remove("root"))?),
        Material::Portrait => None,
    };
    let limit = match kind {
        Material::Portrait => parse_limit(query.remove("limit"))?,
        Material::Book | Material::Tree => 0,
    };
    if !query.is_empty() {
        return Err(invalid());
    }
    let keys = if matches!(kind, Material::Tree) {
        Some(transport::session_keys(scope.clone()).await?)
    } else {
        None
    };
    let value = rest_dispatch::submit(scope, Access::Read, move |ctx| {
        reads::with_memory_store(ctx, space, |store, _| match kind {
            Material::Book => {
                let material = service::book_material_from_store(
                    store,
                    root.as_deref().unwrap_or_default(),
                )
                .map_err(material_error)?;
                serde_json::to_value(material).map_err(|err| write_failure(err.into()))
            }
            Material::Portrait => service::portrait_material_from_store(store, limit)
                .map_err(write_failure),
            Material::Tree => {
                let keys = keys.as_ref().ok_or_else(transport::unavailable)?;
                let material = service::tree_material_from_store(
                    store,
                    keys,
                    root.as_deref().unwrap_or_default(),
                )
                .map_err(material_error)?;
                serde_json::to_value(material).map_err(|err| write_failure(err.into()))
            }
        })
    })
    .await?;
    transport::json_response(StatusCode::OK, value)
}
