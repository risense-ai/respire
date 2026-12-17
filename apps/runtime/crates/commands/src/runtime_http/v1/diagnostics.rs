//! Additive /v1/memory-revision and /v1/doctor diagnostic read endpoints.
use super::{
    registration::{bind, RouteSpec, Verb},
    rest_dispatch::{self, Access},
    transport::{self, invalid},
    writes::write_failure,
    V1Result,
};
use axum::{
    extract::{ConnectInfo, Request, State},
    http::StatusCode,
    response::Response,
    Router,
};
use serde_json::Value;
use std::{net::SocketAddr, time::Duration};
use tokio::sync::Semaphore;

static DOCTOR_BUDGET: Semaphore = Semaphore::const_new(2);

pub(super) fn routes(bound: SocketAddr) -> Router {
    let router = bind(
        Router::new(),
        RouteSpec::new(Verb::Get, "/v1/memory-revision", "getMemoryRevision"),
        memory_revision,
    );
    let router = bind(
        router,
        RouteSpec::new(Verb::Get, "/v1/capabilities", "getCapabilities"),
        capabilities,
    );
    bind(
        router,
        RouteSpec::new(Verb::Get, "/v1/doctor", "getDoctor"),
        doctor,
    )
    .with_state(bound)
}

async fn memory_revision(
    State(bound): State<SocketAddr>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    let scope = transport::authorize(&parts, peer, bound).await?;
    if parts.uri.query().is_some() {
        return Err(invalid());
    }
    transport::json_optional::<Value>(body, 0).await?;
    let value = rest_dispatch::submit(scope, Access::Read, move |_| {
        let rev = respire_app::service::memory_revision().map_err(write_failure)?;
        serde_json::to_value(rev).map_err(|err| write_failure(err.into()))
    })
    .await?;
    transport::json_response(StatusCode::OK, value)
}

async fn capabilities(
    State(bound): State<SocketAddr>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    let scope = transport::authorize(&parts, peer, bound).await?;
    if parts.uri.query().is_some() {
        return Err(invalid());
    }
    transport::json_optional::<Value>(body, 0).await?;
    let value = rest_dispatch::submit(scope, Access::Read, move |_| {
        Ok(crate::engine::capabilities_summary())
    })
    .await?;
    transport::json_response(StatusCode::OK, value)
}

async fn doctor(
    State(bound): State<SocketAddr>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    let scope = transport::authorize(&parts, peer, bound).await?;
    transport::json_optional::<Value>(body, 0).await?;
    let mut query = transport::query(parts.uri.query())?;
    let remote = match query.remove("remote").as_deref() {
        None => false,
        Some("true") => true,
        Some("false") => false,
        Some(_) => return Err(invalid()),
    };
    if !query.is_empty() {
        return Err(invalid());
    }
    let selection = rest_dispatch::submit(scope.clone(), Access::Read, |ctx| {
        ctx.store.active_selection().map_err(write_failure)
    })
    .await?;
    let permit = DOCTOR_BUDGET.try_acquire().map_err(|_| transport::unavailable())?;
    let value = tokio::time::timeout(
        Duration::from_secs(180),
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let envelope = respire_app::core_sdk::profiles::scoped(selection, || {
                crate::engine::runtime_doctor_envelope(remote)
            })
            .map_err(write_failure)?;
            serde_json::to_value(envelope).map_err(|err| write_failure(err.into()))
        }),
    )
    .await
    .map_err(|_| transport::unavailable())?
    .map_err(|_| transport::unavailable())??;
    rest_dispatch::submit(scope, Access::Read, |_| Ok(Value::Null)).await?;
    transport::json_response(StatusCode::OK, value)
}
