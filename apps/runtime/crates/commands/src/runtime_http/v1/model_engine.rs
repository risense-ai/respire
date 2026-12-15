//! Additive /v1/models/engine read and update endpoints.
use super::{
    problem::Problem,
    reads,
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
    let router = bind(
        Router::new(),
        RouteSpec::new(Verb::Get, "/v1/models/engine", "getModelEngine"),
        get,
    );
    let router = bind(
        router,
        RouteSpec::new(Verb::Patch, "/v1/models/engine", "setModelEngine"),
        patch,
    );
    bind(
        router,
        RouteSpec::new(Verb::Post, "/v1/models/active/probe", "probeActiveModel"),
        probe_active,
    )
    .method_not_allowed_fallback(super::method_not_allowed)
    .with_state(bound)
}

const DEFAULT_ACTIVE_PROBE_TEXT: &str =
    "\u{672c}\u{5730}\u{63a8}\u{7406}\u{5f15}\u{64ce}\u{9a8c}\u{8bc1}\u{ff1a}\u{8bb0}\u{5fc6}\u{68c0}\u{7d22}";

fn parse_probe_active_text(body: Option<Value>) -> V1Result<String> {
    let Some(value) = body else {
        return Ok(DEFAULT_ACTIVE_PROBE_TEXT.to_owned());
    };
    let Some(map) = value.as_object() else {
        return Err(invalid());
    };
    if map.keys().any(|key| key != "text") {
        return Err(invalid());
    }
    match map.get("text") {
        None => Ok(DEFAULT_ACTIVE_PROBE_TEXT.to_owned()),
        Some(Value::String(s)) => Ok(if s.trim().is_empty() {
            DEFAULT_ACTIVE_PROBE_TEXT.to_owned()
        } else {
            s.clone()
        }),
        Some(_) => Err(invalid()),
    }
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

async fn probe_active(
    State(bound): State<SocketAddr>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    let scope = transport::authorize(&parts, peer, bound).await?;
    if parts.uri.query().is_some() {
        return Err(invalid());
    }
    let text = parse_probe_active_text(transport::json_optional::<Value>(body, 32 * 1024).await?)?;
    let probe_scope = scope.clone();
    let (model, selection) = rest_dispatch::submit(scope, Access::Read, |ctx| {
        reads::with_memory_store(ctx, None, |store, _| {
            let model = store.retrieval_model().map_err(|_| unavailable())?;
            let selection = store.active_selection().map_err(|_| unavailable())?;
            Ok((model, selection))
        })
    })
    .await?;
    let value = tokio::time::timeout(
        std::time::Duration::from_secs(180),
        tokio::task::spawn_blocking(move || {
            respire_app::core_sdk::profiles::scoped(selection, || {
                respire_app::memory::bge::BgeEmbedder::load_model(&model)?.probe(&text)
            })
        }),
    )
    .await
    .map_err(|_| unavailable())?
    .map_err(|_| unavailable())?
    .map_err(|_| {
        Problem::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "model_probe_failed",
            "Active model probe failed",
        )
    })?;
    if !probe_scope.bearer_is_current() {
        return Err(transport::unauthorized());
    }
    transport::json_response(StatusCode::OK, value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_active_text_validates_shape_and_defaults() -> anyhow::Result<()> {
        assert_eq!(parse_probe_active_text(None)?, DEFAULT_ACTIVE_PROBE_TEXT);
        assert_eq!(
            parse_probe_active_text(Some(serde_json::json!({})))?,
            DEFAULT_ACTIVE_PROBE_TEXT
        );
        assert_eq!(
            parse_probe_active_text(Some(serde_json::json!({"text": "   "})))?,
            DEFAULT_ACTIVE_PROBE_TEXT
        );
        assert_eq!(
            parse_probe_active_text(Some(serde_json::json!({"text": "bench 1"})))?,
            "bench 1"
        );
        for bad in [
            serde_json::json!(["bench"]),
            serde_json::json!({"text": null}),
            serde_json::json!({"text": 123}),
            serde_json::json!({"text": "ok", "extra": true}),
        ] {
            assert!(parse_probe_active_text(Some(bad)).is_err());
        }
        Ok(())
    }
}
