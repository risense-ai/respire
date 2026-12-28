use axum::{
    body::{self, Body},
    extract::{ConnectInfo, Request, State},
    http::{self, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::any,
    Router,
};
use std::net::SocketAddr;

mod compatibility;
#[path = "v1/health.rs"]
mod health;
mod library;
#[path = "v1/diagnostics.rs"]
mod diagnostics;
#[path = "v1/materials.rs"]
mod materials;
#[path = "v1/memory_export.rs"]
mod memory_export;
#[path = "v1/memory_share.rs"]
mod memory_share;
#[path = "v1/organize_analysis.rs"]
mod organize_analysis;
#[path = "v1/organize_plan.rs"]
mod organize_plan;
#[path = "v1/organize_resort.rs"]
mod organize_resort;
#[path = "v1/session_import.rs"]
mod session_import;
mod diary;
mod backup_export;
mod host_config;
mod host_config_patch;
mod model_actions;
mod model_engine;
mod models;
pub(crate) mod operations;
pub(super) mod owner_control;
mod owner_handshake;
mod owner_native;
mod owner_operations;
mod owner_request;
mod owner_routes;
mod owner_scope;
mod private_backup_route;
mod private_model_install;
mod private_model_route;
pub(super) mod problem;
mod reads;
#[path = "v1/light_snapshot.rs"]
mod light_snapshot;
mod recall;
mod recall_dispatch;
mod registration;
mod rest_dispatch;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
mod device_spaces;
mod transport;
mod writes;
#[cfg(test)]
mod route_parity;
use registration::{bind, RouteSpec, Verb};
use problem::{Problem, V1Result};

#[derive(Clone)]
pub(super) struct V1State {
    bound: SocketAddr,
    allow_lan: bool,
}

#[cfg(test)]
pub(super) fn router(bound: SocketAddr) -> Router {
    router_with_lan(bound, false)
}

fn local_addr(parts: &http::request::Parts, bound: SocketAddr) -> SocketAddr {
    parts
        .extensions
        .get::<crate::network::LocalAddr>()
        .map(|addr| addr.0)
        .unwrap_or(bound)
}

pub(super) fn router_with_lan(bound: SocketAddr, allow_lan: bool) -> Router {
    let state = V1State { bound, allow_lan };
    const HEALTH: RouteSpec = RouteSpec::new(Verb::Get, "/v1/health", "getHealth");
    let router = bind(Router::new(), HEALTH, health::get)
        // Explicit routes are merged here by operation-owning modules.
        .route("/v1", any(not_found))
        .route("/v1/", any(not_found))
        .route("/v1/{*unmatched}", any(not_found))
        .method_not_allowed_fallback(method_not_allowed)
        .layer(middleware::from_fn_with_state(state.clone(), admit))
        .with_state(state.clone())
        .merge(bind(Router::new(), RouteSpec::new(Verb::Post, "/v1/library/create", "createLocalLibrary"),
            move |ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>, request: Request|
                library::initialize(library::Action::Create, request, peer, bound)))
        .merge(bind(Router::new(), RouteSpec::new(Verb::Post, "/v1/library/migrate", "migrateLocalLibrary"),
            move |ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>, request: Request|
                library::initialize(library::Action::Migrate, request, peer, bound)))
        .merge(owner_handshake::routes(bound))
        .merge(owner_routes::routes(state.clone()))
        .merge(bind(Router::new(), RouteSpec::new(Verb::Post, "/v1/host/transactions/logout", "executeLogoutTransaction"),
            move |ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>, request: Request|
                owner_control::host_logout(request, peer, bound)))
        .merge(private_model_route::routes(bound))
        .merge(private_model_install::routes(bound))
        .merge(private_backup_route::routes(bound))
        .merge(model_actions::routes(bound))
        .merge(model_engine::routes(bound))
        .merge(operations::index_rebuild::routes(bound))
        .merge(reads::routes(bound))
        .merge(diagnostics::routes(bound))
        .merge(materials::routes(bound))
        .merge(memory_export::routes(bound))
        .merge(memory_share::routes(bound))
        .merge(organize_analysis::routes(bound))
        .merge(organize_plan::routes(bound))
        .merge(organize_resort::routes(bound))
        .merge(session_import::routes(bound))
        .merge(host_config::routes(bound))
        .merge(recall::routes(bound))
        .merge(diary::routes(bound))
        .merge(writes::routes(bound))
        .merge(bind(
            Router::new(),
            RouteSpec::new(Verb::Get, "/v1/backups/export", "exportBackup"),
            move |ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
                  request: Request| backup_export::get(bound, peer, request),
        ))
        .merge(bind(
            Router::new(),
            RouteSpec::new(Verb::Post, "/v1/backups/import", "importBackup"),
            move |ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
                  request: Request| operations::backup_import::enqueue(bound, peer, request),
        ))
        .merge(operations::organize_split::routes(bound))
        .merge(operations::routes(bound));
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    let router = router.merge(device_spaces::routes(bound));
    router.layer(axum::Extension(state))
}

async fn not_found() -> Problem {
    Problem::new(StatusCode::NOT_FOUND, "route_not_found", "Route not found")
}

async fn method_not_allowed() -> Problem {
    Problem::new(
        StatusCode::METHOD_NOT_ALLOWED,
        "method_not_allowed",
        "Method not allowed",
    )
}

async fn admit(
    State(state): State<V1State>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request,
    next: Next,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    let local = local_addr(&parts, state.bound);
    let budget = if parts.uri.path() == "/v1/health" {
        &health::HEALTH_BUDGET
    } else {
        &owner_control::AUTH_BUDGET
    };
    let lan_cred = if peer.ip().is_loopback() {
        owner_request::validate(&parts, peer)?;
        super::authorize_headers_parts(&parts, peer, local, state.allow_lan)
            .map_err(owner_request::denial_problem)?;
        None
    } else {
        Some(transport::require_local_bearer_with_lan(&parts, peer, local, state.allow_lan, budget).await?)
    };
    let result = tokio::time::timeout(
        crate::network::IO_WAIT,
        body::to_bytes(body, super::MAX_BODY as usize),
    )
    .await;
    let body = match result {
        Ok(Ok(bytes)) => Body::from(bytes),
        Ok(Err(_)) => {
            return Ok(close_connection(Problem::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "request_body_limit",
                "Request body exceeds runtime frame limit",
            )))
        }
        Err(_) => {
            return Ok(close_connection(Problem::new(
                StatusCode::REQUEST_TIMEOUT,
                "request_body_timeout",
                "Request body incomplete",
            )))
        }
    };
    if let Some(cred) = lan_cred {
        owner_control::bounded_on(budget, move || {
            if transport::bearer_is_current(&cred) {
                Ok(())
            } else {
                Err(transport::unauthorized())
            }
        })
        .await?;
    }
    Ok(next.run(Request::from_parts(parts, body)).await)
}

fn close_connection(problem: Problem) -> Response {
    let mut response = problem.into_response();
    response.headers_mut().insert(
        http::header::CONNECTION,
        http::HeaderValue::from_static("close"),
    );
    response
}
