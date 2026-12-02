#![cfg(test)]
use super::super::{connection_info, router_with_lan};
use crate::network::ConnectionPeer;
use anyhow::{Context, Result};
use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::{header, Request},
    middleware,
    response::Response,
    Router,
};
use serde_json::Value;
use std::{
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    process::Command,
    time::Duration,
};
use tower::ServiceExt;

const CHILD: &str = "RSRS_LAN_AUTH_TEST_CHILD";
pub(super) const TOKEN_ENV: &str = "RSRS_RPC_TOKEN";
pub(super) const ENV_TOKEN: &str = "fixture-env-token-012-012-012-012";
pub(super) const WRONG: &str = "fixture-wrong-token-012-012-012-012";
pub(super) const LOCAL_TOKEN: &str = "fixture-local-runtime-token";
pub(super) const LAN: SocketAddr =
    SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, 10), 32100));
const REMOTE: SocketAddr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, 20), 42424));
pub(super) const LOOPBACK: SocketAddr =
    SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 32100));
pub(super) const WAIT: Duration = Duration::from_secs(5);
pub(super) const RESET: (&str, &str) = ("POST", "/api/runtime/lan-token/reset");
pub(super) const REVOKE: (&str, &str) = ("DELETE", "/api/runtime/lan-token");

pub(super) fn isolated(
    module_path: &str,
    test: &str,
    run: impl FnOnce() -> Result<()>,
) -> Result<()> {
    if std::env::var_os(CHILD).is_some() {
        let _guard = crate::TEST_ENV_LOCK.lock().expect("test environment lock");
        return run();
    }
    let root = tempfile::tempdir()?;
    #[cfg(unix)]
    let profile = root.path().canonicalize()?;
    #[cfg(windows)]
    let profile = root.path();
    let module = module_path.split_once("::").context("test module")?.1;
    let output = Command::new(std::env::current_exe()?)
        .args(["--exact", &format!("{module}::{test}"), "--nocapture"])
        .env(CHILD, "1")
        .env("RSRS_DATA_DIR", profile)
        .env("RSRS_CORE_TEST_MODE", "1")
        .env_remove(TOKEN_ENV)
        .env_remove("RSRS_DEFAULT_DATA_DIR")
        .env_remove("RSRS_RPC_PORT")
        .env_remove("RSRS_ADDR")
        .env_remove("RSRS_TOKEN")
        .output()?;
    anyhow::ensure!(
        output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
        "{test} failed in isolated process\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    Ok(())
}

pub(super) fn run_http<T>(run: impl std::future::Future<Output = Result<T>>) -> Result<T> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(run)
}

pub(super) fn app(bound: SocketAddr, allow_lan: bool) -> Router {
    router_with_lan(bound, allow_lan).layer(middleware::from_fn(connection_info))
}

pub(super) async fn send(
    app: &Router,
    route: (&str, &str),
    local: SocketAddr,
    headers: &[(&str, &str)],
    body: Body,
) -> Result<Response> {
    let mut request = Request::builder().method(route.0).uri(route.1);
    if !headers.iter().any(|(name, _)| *name == "host") {
        request = request.header(header::HOST, local.to_string());
    }
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let remote = if local.ip().is_loopback() { LOOPBACK } else { REMOTE };
    let mut request = request.body(body)?;
    request.extensions_mut().insert(ConnectInfo(ConnectionPeer {
        remote,
        local: Some(local),
    }));
    Ok(tokio::time::timeout(WAIT, app.clone().oneshot(request)).await??)
}

pub(super) async fn get(app: &Router, path: &str, token: &str) -> Result<Response> {
    send(app, ("GET", path), LAN, &[("x-respire-token", token)], Body::empty()).await
}

pub(super) async fn payload(response: Response, status: u16) -> Result<Value> {
    assert_eq!(response.status(), status);
    let bytes = tokio::time::timeout(WAIT, to_bytes(response.into_body(), 64 * 1024)).await??;
    Ok(serde_json::from_slice(&bytes)?)
}

pub(super) async fn manage(
    app: &Router,
    route: (&str, &str),
    extra: &[(&str, &str)],
) -> Result<Response> {
    let auth = format!("Bearer {LOCAL_TOKEN}");
    let mut headers = vec![("authorization", auth.as_str())];
    headers.extend_from_slice(extra);
    send(app, route, LOOPBACK, &headers, Body::empty()).await
}
