#![cfg(test)]
use super::super::{connection_info, lan_auth::*, router_with_lan};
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
use sha2::{Digest, Sha256};
use std::{
    fs,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    process::Command,
    sync::Barrier,
    thread,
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

pub(super) fn isolated(module_path: &str, test: &str, run: impl FnOnce() -> Result<()>) -> Result<()> {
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

pub(super) async fn manage(app: &Router, route: (&str, &str), extra: &[(&str, &str)]) -> Result<Response> {
    let auth = format!("Bearer {LOCAL_TOKEN}");
    let mut headers = vec![("authorization", auth.as_str())];
    headers.extend_from_slice(extra);
    send(app, route, LOOPBACK, &headers, Body::empty()).await
}

#[test]
fn ipv4_bind_policy() -> Result<()> {
    for (host, addr) in [
        ("127.0.0.1", "127.0.0.1:32100"),
        ("localhost", "127.0.0.1:32100"),
        ("127.0.0.2", "127.0.0.2:32100"),
    ] {
        assert_eq!(validate_host_policy(host, false)?, BindPolicy::Loopback(host.into()));
        assert_eq!(resolve_bind_addr(host, false, 32100)?, addr.parse()?);
    }
    assert_eq!(validate_host_policy("127.0.0.1", true)?, BindPolicy::AllowLan);
    assert_eq!(resolve_bind_addr("127.0.0.1", true, 32100)?, "0.0.0.0:32100".parse()?);
    for (host, allow_lan) in ["0.0.0.0", "::", "::1", "[::1]", "192.168.1.10"]
        .map(|host| (host, false))
        .into_iter()
        .chain(["localhost", "127.0.0.2", "0.0.0.0", "192.168.1.10"].map(|host| (host, true)))
    {
        assert!(validate_host_policy(host, allow_lan).is_err(), "{host} {allow_lan}");
        assert!(resolve_bind_addr(host, allow_lan, 32100).is_err(), "{host} {allow_lan}");
    }
    Ok(())
}

#[test]
fn hash_round_trip_rotation_and_revoke() -> Result<()> {
    isolated(module_path!(), "hash_round_trip_rotation_and_revoke", || {
        let path = lan_token_hash_path();
        let mut last_salt = String::new();
        let mut previous: Option<(String, [u8; 32])> = None;
        for _ in 0..2 {
            let token = reset_lan_token().expect("reset LAN token");
            let record = fs::read_to_string(&path)?;
            let (salt, digest) = record
                .strip_prefix("v1:sha256:")
                .and_then(|record| record.split_once(':'))
                .context("salted record")?;
            assert_eq!(salt.len(), 32);
            assert_ne!(salt, last_salt);
            assert!(!record.contains(&token));
            let mut expected = Sha256::new();
            expected.update(hex::decode(salt)?);
            expected.update(token.as_bytes());
            assert_eq!(hex::encode(expected.finalize()), digest);
            assert_eq!(lan_token_source()?, LanTokenSource::Hash);
            let fingerprint = verify_lan_token(&token).context("reset token should verify")?;
            assert!(lan_record_is_current(&fingerprint));
            assert!(verify_lan_token(WRONG).is_none());
            if let Some((old, fingerprint)) = previous.take() {
                assert!(verify_lan_token(&old).is_none());
                assert!(!lan_record_is_current(&fingerprint));
            }
            last_salt = salt.to_owned();
            previous = Some((token, fingerprint));
        }
        let (token, fingerprint) = previous.context("rotated token")?;
        revoke_lan_token().expect("revoke LAN token");
        assert!(!path.try_exists()?);
        assert_eq!(lan_token_source()?, LanTokenSource::None);
        assert!(verify_lan_token(&token).is_none());
        assert!(!lan_record_is_current(&fingerprint));
        Ok(())
    })
}

#[test]
fn env_token_precedence_validation_and_management() -> Result<()> {
    isolated(module_path!(), "env_token_precedence_validation_and_management", || {
        let hash_token = reset_lan_token().expect("reset before environment override");
        let original = fs::read(lan_token_hash_path())?;
        for invalid in ["short", &format!("{ENV_TOKEN} "), &format!("{ENV_TOKEN}\t"), &format!("{ENV_TOKEN}\x7f")] {
            std::env::set_var(TOKEN_ENV, invalid);
            let error = require_lan_token_configured().expect_err("invalid environment token");
            assert!(error.to_string().contains(TOKEN_ENV));
            assert!(verify_lan_token(&hash_token).is_none());
        }
        std::env::set_var(TOKEN_ENV, ENV_TOKEN);
        assert_eq!(lan_token_source()?, LanTokenSource::Env);
        assert!(verify_lan_token(ENV_TOKEN).is_some());
        assert!(verify_lan_token(&hash_token).is_none());
        assert!(matches!(reset_lan_token(), Err(TokenManageError::ManagedByEnv)));
        assert!(matches!(revoke_lan_token(), Err(TokenManageError::ManagedByEnv)));
        assert_eq!(fs::read(lan_token_hash_path())?, original);
        Ok(())
    })
}

#[test]
fn corrupt_oversized_and_linked_records_fail_closed() -> Result<()> {
    isolated(module_path!(), "corrupt_oversized_and_linked_records_fail_closed", || {
        let token = reset_lan_token().expect("reset before corrupting record");
        let path = lan_token_hash_path();
        let valid = fs::read(&path)?;
        let mut oversized = valid.clone();
        oversized.resize(513, b'x');
        for (record, message) in [
            (b"malformed".as_slice(), "invalid LAN token record"),
            (&oversized, "LAN token record is too large"),
        ] {
            fs::write(&path, record)?;
            assert_eq!(require_lan_token_configured().expect_err(message).to_string(), message);
            assert!(verify_lan_token(&token).is_none());
        }
        #[cfg(unix)]
        {
            let target = path.with_file_name("real-token.hash");
            fs::write(&target, &valid)?;
            fs::remove_file(&path)?;
            std::os::unix::fs::symlink(&target, &path)?;
            assert!(matches!(reset_lan_token(), Err(TokenManageError::Internal(_))));
            assert!(matches!(revoke_lan_token(), Err(TokenManageError::Internal(_))));
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            // The system-created compatibility junction is a read-only fixture.
            let home = std::env::var_os("USERPROFILE").context("Windows user profile")?;
            let junction = std::path::PathBuf::from(home).join("Application Data");
            assert_ne!(fs::symlink_metadata(&junction)?.file_attributes() & 0x400, 0);
            std::env::set_var("RSRS_DATA_DIR", junction);
        }
        let error = require_lan_token_configured().expect_err("linked record");
        assert!(error.to_string().contains("symlink") || error.to_string().contains("reparse point"));
        assert!(verify_lan_token(&token).is_none());
        Ok(())
    })
}

#[test]
fn concurrent_resets_publish_one_current_token() -> Result<()> {
    isolated(module_path!(), "concurrent_resets_publish_one_current_token", || {
        let path = lan_token_hash_path();
        let barrier = Barrier::new(8);
        let tokens = thread::scope(|scope| {
            let jobs: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        barrier.wait();
                        reset_lan_token().expect("concurrent reset")
                    })
                })
                .collect();
            jobs.into_iter().map(|job| job.join().expect("reset worker")).collect::<Vec<_>>()
        });
        assert_eq!(tokens.iter().collect::<std::collections::BTreeSet<_>>().len(), tokens.len());
        assert_eq!(tokens.iter().filter(|token| verify_lan_token(token).is_some()).count(), 1);
        assert_eq!(fs::read_dir(path.parent().context("runtime directory")?)?.count(), 1);
        Ok(())
    })
}
