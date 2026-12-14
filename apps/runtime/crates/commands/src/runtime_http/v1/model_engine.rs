//! Additive /v1/models/engine read and update endpoints.
use super::{
    problem::Problem,
    registration::{bind, RouteSpec, Verb},
    rest_dispatch::{self, Access},
    transport::{self, invalid, unavailable},
    writes::write_failure,
    V1Result,
};
use axum::{
    extract::{ConnectInfo, Request, State},
    http::StatusCode,
    response::Response,
    Router,
};
use serde::Deserialize;
use serde_json::Value;
use std::net::SocketAddr;

pub(super) fn routes(bound: SocketAddr) -> Router {
    let get_route = bind(
        Router::new(),
        RouteSpec::new(Verb::Get, "/v1/models/engine", "getModelEngine"),
        get,
    );
    bind(
        get_route,
        RouteSpec::new(Verb::Patch, "/v1/models/engine", "setModelEngine"),
        patch,
    )
    .with_state(bound)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetModelEngineRequest {
    engine: Option<String>,
    model: Option<String>,
    expected_revision: Option<String>,
}

async fn get(
    State(bound): State<SocketAddr>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    let scope = transport::authorize(&parts, peer, bound).await?;
    transport::json_optional::<Value>(body, 0).await?;
    if parts.uri.query().is_some() {
        return Err(invalid());
    }
    let value: Value = rest_dispatch::submit(scope, Access::Read, move |_| {
        crate::engine::model_engine_state(None, None, None)
            .map_err(|_| unavailable())
    })
    .await?;
    transport::json_response(StatusCode::OK, value)
}

async fn patch(
    State(bound): State<SocketAddr>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    let scope = transport::authorize(&parts, peer, bound).await?;
    if parts.uri.query().is_some() {
        return Err(invalid());
    }
    let input: SetModelEngineRequest = transport::json(body, 16 * 1024).await?;
    let engine = input.engine.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());
    let model = input.model.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());
    let expected_revision = input
        .expected_revision
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty());
    if engine.is_none() && model.is_none() {
        return Err(invalid());
    }
    if let Some(ref eng) = engine {
        respire_app::memory::onnx::Engine::parse(eng).map_err(|_| invalid())?;
    }
    if let Some(ref variant) = model {
        respire_app::memory::onnx::parse_variant(variant).map_err(|_| invalid())?;
    }
    let value: Value = rest_dispatch::submit(scope, Access::Write, move |_| {
        crate::engine::model_engine_state(
            engine.as_deref(),
            model.as_deref(),
            expected_revision.as_deref(),
        )
        .map_err(|err| {
            let msg = err.to_string();
            if msg.contains("engine revision must be") {
                invalid()
            } else if msg.contains("model profile") || msg.contains("revision conflict") {
                Problem::new(
                    StatusCode::CONFLICT,
                    "model_engine_conflict",
                    "Model engine configuration conflicts with active state.",
                )
            } else {
                write_failure(err)
            }
        })
    })
    .await?;
    transport::json_response(StatusCode::OK, value)
}
