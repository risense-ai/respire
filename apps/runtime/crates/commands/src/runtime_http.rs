//! HTTP RPC/MCP transport with IPv4 loopback by default and token-authenticated
//! LAN access on opt-in.
//!
//! Split-era home: this module serves both the CLI-hosted runtime and the
//! standalone `rsrs-runtime` binary through `respire_commands`; host-specific
//! concerns (MCP bridge, managed-registration id) arrive via `host_hooks`.
pub(crate) mod lan_auth;
mod lan_token_api;
mod lan_token_store;
pub use lan_auth::{require_lan_token_configured, validate_host_policy};
pub(crate) use lan_token_api::authorize_headers_parts;
mod legacy_rpc;
mod v1;
pub(crate) use v1::operations::{DispatchSync, PendingSync};
pub(crate) use v1::owner_control::{start_dispatch as start_owner_dispatch, OwnerTransition};
#[cfg(test)]
mod tests;

pub(crate) fn http_v1_diagnostics() -> serde_json::Value {
    v1::problem::diagnostics()
}

use crate::network::{ConnectionPeer, LocalAddr, Peer};
use axum::{
    extract::{ConnectInfo, Request, State},
    http::{header, request::Parts, HeaderMap, HeaderValue, Method},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use serde_json::json;
use std::{io::Read, net::SocketAddr};

pub(crate) enum Denied {
    Host,
    Origin,
    Token,
}

fn single_header<'a>(headers: &'a HeaderMap, name: &str) -> Result<Option<&'a str>, ()> {
    let mut values = headers.get_all(name).iter();
    let value = values.next().map(HeaderValue::as_bytes);
    if values.next().is_some() {
        return Err(());
    }
    value.map(std::str::from_utf8).transpose().map_err(|_| ())
}

struct HttpRequest {
    method: Method,
    headers: HeaderMap,
    body: std::io::Cursor<Vec<u8>>,
    local: SocketAddr,
}

impl HttpRequest {
    fn from_parts(parts: &Parts, local: SocketAddr) -> Option<Self> {
        Some(Self {
            method: parts.method.clone(),
            headers: parts.headers.clone(),
            body: std::io::Cursor::default(),
            local,
        })
    }

    fn as_reader(&mut self) -> &mut dyn Read {
        &mut self.body
    }
}

const MAX_BODY: u64 = 32 * 1024 * 1024;

fn header_value(req: &HttpRequest, name: &str) -> String {
    req.headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned()
}

fn mcp_http(req: &mut HttpRequest, path: &str, origin: String, lan_fp: Option<[u8; 32]>) -> (u16, &'static str, Vec<u8>) {
    let method_name = match req.method {
        Method::GET => "GET",
        Method::POST => "POST",
        _ => "OTHER",
    };
    let mut body = String::new();
    let admission = if req.method == Method::POST && matches!(path, "/mcp" | "/sse") {
        match crate::rpc_serve::begin_admission(uuid::Uuid::new_v4().to_string(), "mcp_call") {
            Some(admission) => Some(admission),
            None => return (
                503,
                "application/json; charset=utf-8",
                json!({"error":"runtime is draining and rejected new MCP business","code":"runtime_maintenance"})
                    .to_string().into_bytes(),
            ),
        }
    } else {
        None
    };
    let _admission = admission;
    if req.method == Method::POST {
        if req
            .as_reader()
            .take(MAX_BODY + 1)
            .read_to_string(&mut body)
            .is_err()
        {
            return (
                400,
                "application/json; charset=utf-8",
                json!({"error":"request body unreadable"})
                    .to_string()
                    .into_bytes(),
            );
        }
        if body.len() as u64 > MAX_BODY {
            return (
                413,
                "application/json; charset=utf-8",
                json!({"error":"request body exceeds runtime frame limit"})
                    .to_string()
                    .into_bytes(),
            );
        }
    }
    let expected_scope = match single_header(&req.headers, "x-respire-expected-scope") {
        Ok(Some(value)) => match serde_json::from_str(value) {
            Ok(scope) => Some(scope),
            Err(_) => return (400, "application/json", br#"{"error":"invalid expected scope"}"#.to_vec()),
        },
        Ok(None) => None,
        Err(()) => return (400, "application/json", br#"{"error":"ambiguous expected scope"}"#.to_vec()),
    };
    let policy = crate::runtime_mcp::ToolPolicy::from_env().and_then(|policy| {
        if path != "/mcp" {
            return Ok(policy);
        }
        let header = |name: &str| {
            single_header(&req.headers, name).map_err(|()| format!("invalid or duplicate {name}"))
        };
        policy.narrow(header("X-Respire-Mcp-Allow")?, header("X-Respire-Mcp-Deny")?)
    });
    let policy = match policy {
        Ok(policy) => policy,
        Err(error) => return (400, "application/json", json!({"error":error}).to_string().into_bytes()),
    };
    crate::host_hooks::mcp_http_response(crate::host_hooks::McpHttpIn {
        method: method_name.to_owned(),
        path: path.to_owned(),
        origin,
        accept: header_value(req, "Accept"),
        body,
        lan_fp,
        expected_scope,
        policy,
    })
}

fn handle_request(req: &mut HttpRequest, path: &str, lan_fp: Option<[u8; 32]>) -> Response {
    if path == "/api/runtime/unlock" && req.method == Method::POST {
        let reply = |status, bytes| response(status, "application/json", bytes);
        let file_token = crate::net_rpc::read_local_token_file().ok().flatten();
        let env_token = crate::net_rpc::read_env_token();
        let matches_file = lan_token_api::local_bearer_matches(&req.headers, file_token.as_deref());
        let matches_env = lan_token_api::local_bearer_matches(&req.headers, env_token.as_deref());
        if !(matches_file | matches_env) {
            return reply(
                401,
                br#"{"error":"unlock requires host authentication"}"#.to_vec(),
            );
        }
        let mut bytes = Vec::new();
        if req.as_reader().take(65537).read_to_end(&mut bytes).is_err() || bytes.len() > 65536 {
            return reply(400, br#"{"error":"invalid unlock request"}"#.to_vec());
        }
        let result = respire_protocol::credentials::parse_runtime_unlock(&bytes)
            .map_err(anyhow::Error::from)
            .and_then(crate::rpc_serve::unlock_runtime);
        return match result {
            Ok(receipt) if receipt.schema_version == 1 => {
                reply(200, json!({"store_ready":receipt.store_ready}).to_string().into_bytes())
            }
            Ok(receipt) => match serde_json::to_vec(&receipt) {
                Ok(bytes) => reply(200, bytes),
                Err(_) => reply(500, br#"{"error":"invalid_unlock_receipt"}"#.to_vec()),
            },
            Err(_) => reply(
                409,
                serde_json::to_vec(&json!({"error":"runtime_unlock_failed",
                "store_ready":crate::rpc_serve::store_ready()}))
                .unwrap_or_default(),
            ),
        };
    }
    if path == "/api/health" && req.method == Method::GET {
        return response(
            200,
            "application/json; charset=utf-8",
            serde_json::to_vec(&crate::rpc_serve::health_body()).unwrap_or_default(),
        );
    }
    if path == "/api/runtime/stop" && req.method == Method::POST {
        // Coordination-version handshake, not an authorization credential. Old
        // hosts must not detach/replace a manager-supervised process.
        if crate::host_hooks::managed_id().is_some()
            && header_value(req, "X-Respire-Lifecycle") != "coordinator-v1"
        {
            return http_error(409, "managed_lifecycle_required");
        }
        let mut body = String::new();
        if req
            .as_reader()
            .take(4097)
            .read_to_string(&mut body)
            .is_err()
            || body.len() > 4096
        {
            return http_error(400, "invalid_stop_identity");
        }
        let expected: serde_json::Value = match serde_json::from_str(&body) {
            Ok(expected) => expected,
            Err(_) => {
                return response(
                    400,
                    "application/json",
                    br#"{"error":"invalid_stop_identity"}"#.to_vec(),
                )
            }
        };
        let operation_id = match crate::rpc_serve::request_drain_exit(&expected) {
            Ok(operation_id) => operation_id,
            Err(error) => {
                let (status, code) = match error.to_string().as_str() {
                    "stop_identity_mismatch" => (409, "stop_identity_mismatch"),
                    "stop_operation_mismatch" => (409, "stop_operation_mismatch"),
                    "invalid_stop_force" => (400, "invalid_stop_force"),
                    _ => {
                        eprintln!("runtime stop could not be accepted: {error:#}");
                        (503, "stop_unavailable")
                    }
                };
                return http_error(status, code);
            }
        };
        let force_deadline = crate::rpc_serve::stop_force_deadline_ms();
        return response(
            200,
            "application/json; charset=utf-8",
            serde_json::json!({
                "ok": true,
                "server": "respire",
                "request_id": uuid::Uuid::new_v4().to_string(),
                "operation_id": operation_id,
                "state": "accepted",
                "deadline_ms": force_deadline,
                "timeout_state": force_deadline.map(|_| "forced_timeout"),
                "admitted": crate::rpc_serve::admitted_list(),
            })
            .to_string()
            .into_bytes(),
        );
    }
    if path == "/mcp" || path == "/sse" {
        let (status, content_type, body) = mcp_http(req, path, format!("http://{}", req.local), lan_fp);
        return response(status, content_type, body);
    }
    http_error(404, "unknown runtime endpoint")
}

pub struct BoundRuntime {
    pub server: std::net::TcpListener,
    pub url: String,
}

pub fn bind_runtime(port: Option<u16>, host: &str) -> anyhow::Result<BoundRuntime> {
    bind_runtime_with_lan(port, host, false)
}

pub fn bind_runtime_with_lan(
    port: Option<u16>,
    host: &str,
    allow_lan: bool,
) -> anyhow::Result<BoundRuntime> {
    if allow_lan {
        lan_auth::require_lan_token_configured()?;
    }
    let actual = port.unwrap_or_else(crate::net_rpc::rpc_port);
    let address = lan_auth::resolve_bind_addr(host, allow_lan, actual)?;
    let server = std::net::TcpListener::bind(address)
        .map_err(|error| anyhow::anyhow!("failed to bind local runtime at {address}: {error}"))?;
    server.set_nonblocking(true)?;
    let local = server.local_addr()?;
    let url = if allow_lan {
        format!("http://127.0.0.1:{}", local.port())
    } else {
        format!("http://{local}")
    };
    Ok(BoundRuntime { server, url })
}

struct HttpShutdown {
    requested: tokio::sync::Notify,
    drained: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
}

static HTTP_SHUTDOWN: std::sync::OnceLock<HttpShutdown> = std::sync::OnceLock::new();

pub(crate) fn shutdown() -> anyhow::Result<()> {
    use anyhow::Context;
    if let Some(shutdown) = HTTP_SHUTDOWN.get() {
        shutdown.requested.notify_one();
        shutdown
            .drained
            .lock()
            .map_err(|_| anyhow::anyhow!("HTTP shutdown state poisoned"))?
            .recv_timeout(crate::network::IO_WAIT)
            .context("HTTP response drain did not complete")?;
    }
    Ok(())
}

#[cfg(test)]
fn router(bound: SocketAddr) -> axum::Router {
    router_with_lan(bound, false)
}

fn router_with_lan(bound: SocketAddr, allow_lan: bool) -> axum::Router {
    axum::Router::new()
        .fallback(serve_request)
        .with_state((bound, allow_lan))
        .merge(v1::router_with_lan(bound, allow_lan))
}

async fn connection_info(
    ConnectInfo(connection): ConnectInfo<ConnectionPeer>,
    mut request: Request,
    next: Next,
) -> Response {
    request
        .extensions_mut()
        .insert(ConnectInfo(Peer(connection.remote)));
    request.extensions_mut().insert(connection.local);
    if let Some(local) = connection.local {
        request.extensions_mut().insert(LocalAddr(local));
    }
    next.run(request).await
}

pub fn serve_loop(server: std::net::TcpListener) -> anyhow::Result<()> {
    serve_loop_with_lan(server, false)
}

pub fn serve_loop_with_lan(server: std::net::TcpListener, allow_lan: bool) -> anyhow::Result<()> {
    let bound = server.local_addr()?;
    let (finished, drained) = std::sync::mpsc::sync_channel(1);
    HTTP_SHUTDOWN
        .set(HttpShutdown {
            requested: tokio::sync::Notify::new(),
            drained: std::sync::Mutex::new(drained),
        })
        .map_err(|_| anyhow::anyhow!("HTTP server already initialized"))?;
    let shutdown = HTTP_SHUTDOWN
        .get()
        .ok_or_else(|| anyhow::anyhow!("HTTP shutdown state unavailable"))?;
    crate::network::runtime()?.block_on(async move {
        let listener = tokio::net::TcpListener::from_std(server)?;
        let app = router_with_lan(bound, allow_lan).layer(middleware::from_fn(connection_info));
        axum::serve(
            crate::network::Listener(listener),
            app.into_make_service_with_connect_info::<ConnectionPeer>(),
        )
        .with_graceful_shutdown(async move { shutdown.requested.notified().await })
        .await?;
        finished
            .send(())
            .map_err(|_| std::io::Error::other("HTTP shutdown coordinator unavailable"))?;
        // The dispatcher must persist the final receipt before terminating the process.
        std::future::pending::<std::io::Result<()>>().await
    })?;
    Ok(())
}

fn response(status: u16, content_type: &'static str, body: Vec<u8>) -> axum::response::Response {
    let mut response = (
        axum::http::StatusCode::from_u16(status)
            .unwrap_or(axum::http::StatusCode::INTERNAL_SERVER_ERROR),
        body,
    )
        .into_response();
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    if content_type.starts_with("text/event-stream") {
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    }
    response
}

async fn serve_request(
    State((bound, allow_lan)): State<(SocketAddr, bool)>,
    ConnectInfo(Peer(peer)): ConnectInfo<Peer>,
    request: Request,
) -> Response {
    let (parts, body) = request.into_parts();
    if parts.extensions.get::<Option<SocketAddr>>().is_some_and(Option::is_none) {
        return http_error(403, "forbidden host");
    }
    let local = parts
        .extensions
        .get::<LocalAddr>()
        .map_or(bound, |addr| addr.0);
    let Some(mut req) = HttpRequest::from_parts(&parts, local) else {
        return http_error(400, "invalid method");
    };
    let lan_candidate = match authorize_headers_parts(&parts, peer, local, allow_lan) {
        Ok(candidate) => candidate,
        Err(denied) => return lan_token_api::denied_response(denied),
    };
    let lan_fp = if let Some(candidate) = lan_candidate {
        match tokio::task::spawn_blocking(move || lan_auth::verify_lan_token(&candidate)).await {
            Ok(Some(fp)) => Some(fp),
            Ok(None) => return lan_token_api::denied_response(Denied::Token),
            Err(_) => return http_error(503, "runtime handler unavailable"),
        }
    } else {
        None
    };
    use axum::http::Method;
    if parts.uri.authority().is_some() {
        return http_error(404, "unknown runtime endpoint");
    }
    let path = parts.uri.path();
    let token_op = lan_token_api::token_route(&parts.method, path);
    if let Some(resp) = token_op.and_then(|_| lan_token_api::admit_token_route(peer, &req.headers)) {
        return resp;
    }
    if parts.method == Method::POST
        && matches!(path, "/api/runtime/stop" | "/api/runtime/unlock")
        && !peer.ip().is_loopback()
    {
        return http_error(403, "loopback required");
    }
    // Partial bodies wait in a connection future, never the accept loop.
    let bytes = match tokio::time::timeout(
        crate::network::IO_WAIT,
        axum::body::to_bytes(body, MAX_BODY as usize),
    )
    .await
    {
        Ok(Ok(bytes)) => bytes,
        result => {
            let status = if result.is_err() {
                408
            } else if token_op.is_some() {
                400
            } else {
                413
            };
            let mut response = response(
                status,
                "application/json",
                b"{\"error\":\"request body incomplete or exceeds frame limit\"}".to_vec(),
            );
            response.headers_mut().insert(
                axum::http::header::CONNECTION,
                axum::http::HeaderValue::from_static("close"),
            );
            return if token_op.is_some() {
                lan_token_api::with_no_store(response)
            } else {
                response
            };
        }
    };
    if legacy_rpc::matches(&req.method, path) {
        #[cfg(test)]
        if let Some(observer) = parts.extensions.get::<tests::LegacyBodyObserver>() {
            observer.record(path, &bytes);
        }
        return legacy_rpc::deferred_for_peer(bytes, peer, lan_fp).await;
    }
    // Health and stop also acquire synchronous state locks.
    match tokio::task::spawn_blocking(move || {
        if lan_fp.is_some_and(|fp| !lan_auth::lan_record_is_current(&fp)) {
            return http_error(401, "unauthorized");
        }
        if let Some(reset) = token_op {
            return lan_token_api::manage_lan_token(&req.headers, &bytes, reset);
        }
        req.body = std::io::Cursor::new(bytes.to_vec());
        handle_request(&mut req, parts.uri.path(), lan_fp)
    })
    .await
    {
        Ok(response) => response,
        Err(_) => http_error(503, "runtime handler unavailable"),
    }
}

fn http_error(status: u16, message: &str) -> Response {
    response(
        status,
        "application/json; charset=utf-8",
        json!({"error":message}).to_string().into_bytes(),
    )
}

#[cfg(test)]
fn migrate_fixture_library() -> anyhow::Result<()> {
    let root = respire_app::service::data_dir();
    let lock = respire_app::lock::LibraryLock::try_acquire(&root)?;
    respire_app::transport::local::LocalStore::open_with_model_default(
        &root.join("onememory.db"),
        || {
            let mut model = respire_app::embedding::default_selection()?;
            model.generation = respire_app::core_sdk::profiles::generation_key_for_profile(&model)?;
            Ok(Some(model))
        },
    )?;
    lock.migrate_selected_preview(|| false)?;
    Ok(())
}
