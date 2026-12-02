use super::super::{bind_runtime_with_lan, connection_info, lan_auth::*, router_with_lan};
use crate::network::{ConnectionPeer, Listener};
use anyhow::{Context, Result};
use axum::{
    body::{to_bytes, Body, Bytes},
    extract::ConnectInfo,
    http::{header, Request, StatusCode},
    middleware,
    response::Response,
    Router,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    process::Command,
    sync::{mpsc, Barrier},
    thread,
    time::Duration,
};
use tower::ServiceExt;
const CHILD: &str = "RSRS_LAN_AUTH_TEST_CHILD";
const TOKEN_ENV: &str = "RSRS_RPC_TOKEN";
const ENV_TOKEN: &str = "fixture-env-token-012-012-012-012";
const WRONG: &str = "fixture-wrong-token-012-012-012-012";
const LOCAL_TOKEN: &str = "fixture-local-runtime-token";
const LAN: SocketAddr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, 10), 32100));
const REMOTE: SocketAddr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, 20), 42424));
const LOOPBACK: SocketAddr = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 32100));
const WAIT: Duration = Duration::from_secs(5);
const RESET: (&str, &str) = ("POST", "/api/runtime/lan-token/reset");
const REVOKE: (&str, &str) = ("DELETE", "/api/runtime/lan-token");

fn isolated(test: &str, run: impl FnOnce() -> Result<()>) -> Result<()> {
    if std::env::var_os(CHILD).is_some() {
        let _guard = crate::TEST_ENV_LOCK.lock().expect("test environment lock");
        return run();
    }
    let root = tempfile::tempdir()?;
    #[cfg(unix)]
    let profile = root.path().canonicalize()?;
    #[cfg(windows)]
    let profile = root.path();
    let module = module_path!().split_once("::").context("test module")?.1;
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
    isolated("hash_round_trip_rotation_and_revoke", || {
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
    isolated("env_token_precedence_validation_and_management", || {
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
    isolated("corrupt_oversized_and_linked_records_fail_closed", || {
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
    isolated("concurrent_resets_publish_one_current_token", || {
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

fn run_http<T>(run: impl std::future::Future<Output = Result<T>>) -> Result<T> {
    tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(run)
}

fn app(bound: SocketAddr, allow_lan: bool) -> Router {
    router_with_lan(bound, allow_lan).layer(middleware::from_fn(connection_info))
}

async fn send(app: &Router, route: (&str, &str), local: SocketAddr, headers: &[(&str, &str)], body: Body) -> Result<Response> {
    let mut request = Request::builder().method(route.0).uri(route.1);
    if !headers.iter().any(|(name, _)| *name == "host") {
        request = request.header(header::HOST, local.to_string());
    }
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let remote = if local.ip().is_loopback() { LOOPBACK } else { REMOTE };
    let mut request = request.body(body)?;
    request.extensions_mut().insert(ConnectInfo(ConnectionPeer { remote, local: Some(local) }));
    Ok(tokio::time::timeout(WAIT, app.clone().oneshot(request)).await??)
}

async fn get(app: &Router, path: &str, token: &str) -> Result<Response> {
    send(app, ("GET", path), LAN, &[("x-respire-token", token)], Body::empty()).await
}

async fn payload(response: Response, status: u16) -> Result<Value> {
    assert_eq!(response.status(), status);
    let bytes = tokio::time::timeout(WAIT, to_bytes(response.into_body(), 64 * 1024)).await??;
    Ok(serde_json::from_slice(&bytes)?)
}

#[test]
fn binding_loopback_health_and_probe_mode_mismatch() -> Result<()> {
    isolated("binding_loopback_health_and_probe_mode_mismatch", || {
        let error = bind_runtime_with_lan(Some(0), "127.0.0.1", true)
            .err()
            .context("LAN bind should fail with no token")?;
        assert!(error.to_string().contains("--allow-lan requires a configured LAN token"));
        reset_lan_token().expect("configure LAN token");
        for allow_lan in [false, true] {
            let bound = bind_runtime_with_lan(Some(0), "127.0.0.1", allow_lan)?;
            let addr = bound.server.local_addr()?;
            assert_eq!(addr.ip().is_unspecified(), allow_lan);
            let local = SocketAddr::from(([127, 0, 0, 1], addr.port()));
            assert_eq!(bound.url, format!("http://{local}"));
            *crate::rpc_worker::WEB_URL.lock().expect("fixture URL") = bound.url.clone();
            crate::rpc_worker::set_lan_enabled(allow_lan);
            crate::rpc_worker::write_endpoint(&bound.url)?;
            let endpoint: Value = serde_json::from_slice(&fs::read(crate::rpc_worker::endpoint_path())?)?;
            assert_eq!(endpoint["url"], bound.url);
            assert_eq!(endpoint.get("lan_enabled"), allow_lan.then_some(&Value::Bool(true)));
            std::env::set_var("RSRS_RPC_PORT", addr.port().to_string());
            run_http(async {
                let listener = Listener(tokio::net::TcpListener::from_std(bound.server)?);
                let server =
                    tokio::spawn(
                        async move { axum::serve(listener, app(addr, allow_lan).into_make_service_with_connect_info::<ConnectionPeer>()).await },
                    );
                let reply = super::exchange(local, format!("GET /api/health HTTP/1.1\r\nHost: {local}\r\nConnection: close\r\n\r\n")).await?;
                let (status, health) = super::body(&reply)?;
                assert_eq!(status, 200);
                assert_eq!(health["url"], bound.url);
                assert_eq!(health.get("lan_enabled"), allow_lan.then_some(&Value::Bool(true)));
                assert_eq!(health["lan_token_source"], "hash");
                tokio::task::spawn_blocking(move || -> Result<()> {
                    assert!(crate::rpc_serve::probe_runtime_with_lan(allow_lan)?);
                    let error = crate::rpc_serve::probe_runtime_with_lan(!allow_lan).expect_err("conflicting mode should fail");
                    assert!(error.to_string().contains("running Runtime LAN mode mismatch"));
                    Ok(())
                })
                .await??;
                server.abort();
                Ok(())
            })?;
        }
        Ok(())
    })
}

#[test]
fn remote_credentials_and_connection_headers() -> Result<()> {
    isolated("remote_credentials_and_connection_headers", || {
        run_http(async {
            std::env::set_var(TOKEN_ENV, ENV_TOKEN);
            assert!(crate::host_hooks::install(crate::host_hooks::HostHooks {
                mcp_http_response: Some(crate::runtime_mcp::http_response),
                ..Default::default()
            }));
            let app = app(SocketAddr::from(([0, 0, 0, 0], LAN.port())), true);
            let auth = format!("Bearer {ENV_TOKEN}");
            let wrong = format!("Bearer {WRONG}");
            let origin = format!("http://{LAN}");
            let localhost = format!("localhost:{}", LAN.port());
            for route in [("POST", "/api/rpc"), ("GET", "/v1/health"), ("POST", "/v1/sync/trigger")] {
                let unreadable = Body::from_stream(futures_util::stream::poll_fn::<std::io::Result<Bytes>, _>(|_| {
                    panic!("unauthenticated request polled its body")
                }));
                assert_eq!(send(&app, route, LAN, &[], unreadable).await?.status(), 401, "{route:?}");
            }
            for path in ["/api/health", "/v1/health"] {
                for headers in [
                    vec![("authorization", wrong.as_str())],
                    vec![("x-respire-token", WRONG)],
                    vec![("authorization", auth.as_str()); 2],
                    vec![("x-respire-token", ENV_TOKEN); 2],
                    vec![("authorization", auth.as_str()), ("x-respire-token", WRONG)],
                ] {
                    assert_eq!(send(&app, ("GET", path), LAN, &headers, Body::empty()).await?.status(), 401, "{path}");
                }
                for (name, value, expected) in [
                    ("host", localhost.clone(), "forbidden host"),
                    ("origin", format!("http://{localhost}"), "forbidden origin"),
                ] {
                    let response = send(&app, ("GET", path), LAN, &[("authorization", &auth), (name, &value)], Body::empty()).await?;
                    let problem = payload(response, 403).await?;
                    assert!(problem["error"] == expected || problem["code"] == expected.replace(' ', "_"));
                }
            }
            let mut mismatches = Vec::new();
            for headers in [
                vec![("authorization", auth.as_str()), ("origin", &origin)],
                vec![("x-respire-token", ENV_TOKEN)],
                vec![("authorization", auth.as_str()), ("x-respire-token", ENV_TOKEN)],
            ] {
                let health = send(&app, ("GET", "/api/health"), LAN, &headers, Body::empty()).await?;
                assert_eq!(payload(health, 200).await?["lan_token_source"], "env");
                for path in ["/api/rpc", "/rpc"] {
                    let response = send(&app, ("POST", path), LAN, &headers, Body::from("{}")).await?;
                    assert_eq!(payload(response, 400).await?["error"], "rpc body is not JSON", "{path}");
                }
                for path in ["/sse", "/mcp"] {
                    let sse = send(&app, ("GET", path), LAN, &headers, Body::empty()).await?;
                    assert_eq!(sse.status(), 200);
                    assert!(sse.headers()[header::CONTENT_TYPE].to_str()?.starts_with("text/event-stream"));
                    assert_eq!(
                        to_bytes(sse.into_body(), 1024).await?,
                        format!("event: endpoint\ndata: {origin}/mcp\n\n").as_bytes()
                    );
                }
                let status = send(&app, ("GET", "/v1/health"), LAN, &headers, Body::empty()).await?.status();
                if status != StatusCode::OK {
                    mismatches.push((headers.iter().map(|(name, _)| *name).collect::<Vec<_>>(), status));
                }
            }
            assert!(mismatches.is_empty(), "/v1/health rejected valid credentials: {mismatches:?}");
            Ok(())
        })
    })
}

#[test]
fn remote_host_operations_are_forbidden() -> Result<()> {
    isolated("remote_host_operations_are_forbidden", || {
        run_http(async {
            let token = reset_lan_token().expect("configure LAN token");
            let auth = format!("Bearer {token}");
            let app = app(LAN, true);
            for route in [
                ("POST", "/api/runtime/stop"),
                ("POST", "/api/runtime/unlock"),
                RESET,
                REVOKE,
                ("POST", "/v1/auth/handshake"),
                ("POST", "/v1/host/transactions/logout"),
                ("POST", "/api/runtime/private-model/remove"),
                ("POST", "/api/runtime/private-model/install"),
                ("HEAD", "/api/runtime/private-model/install"),
                ("POST", "/api/runtime/private-backup/confirm"),
            ] {
                let result = send(&app, route, LAN, &[("authorization", &auth)], Body::from("{}")).await?;
                assert_eq!(result.status(), 403, "{route:?}");
            }
            for path in ["/api/rpc", "/rpc"] {
                for method in ["runtime.stop", "core_config.read", "core_config.validate", "core_config.apply"] {
                    let body = json!({"v":1,"id":"fixture","method":method});
                    let reply = send(&app, ("POST", path), LAN, &[("authorization", &auth)], Body::from(body.to_string())).await?;
                    assert_eq!(payload(reply, 403).await?["error"], "loopback required", "{path} {method}");
                }
            }
            Ok(())
        })
    })
}

async fn manage(app: &Router, route: (&str, &str), extra: &[(&str, &str)]) -> Result<Response> {
    let auth = format!("Bearer {LOCAL_TOKEN}");
    let mut headers = vec![("authorization", auth.as_str())];
    headers.extend_from_slice(extra);
    send(app, route, LOOPBACK, &headers, Body::empty()).await
}

#[test]
fn local_management_auth_csrf_conflict_and_hot_rotation() -> Result<()> {
    isolated("local_management_auth_csrf_conflict_and_hot_rotation", || {
        run_http(async {
            let old = reset_lan_token().expect("configure LAN token");
            fs::write(crate::net_rpc::token_path(), LOCAL_TOKEN)?;
            let app = app(LOOPBACK, true);
            for route in [RESET, REVOKE] {
                for headers in [vec![], vec![("x-respire-token", LOCAL_TOKEN)], vec![("authorization", "Bearer wrong")]] {
                    assert_eq!(send(&app, route, LOOPBACK, &headers, Body::empty()).await?.status(), 401);
                }
                let origin = format!("http://{LOOPBACK}");
                for header in [("origin", origin.as_str()), ("cookie", "fixture=1")] {
                    let reply = manage(&app, route, &[header]).await?;
                    assert_eq!(payload(reply, 403).await?["error"], "forbidden browser credentials");
                }
                std::env::set_var(TOKEN_ENV, ENV_TOKEN);
                let reply = manage(&app, route, &[]).await?;
                assert_eq!(reply.headers()[header::CACHE_CONTROL], "no-store");
                assert_eq!(payload(reply, 409).await?["error"], "lan_token_managed_by_env");
                std::env::remove_var(TOKEN_ENV);
            }
            assert_eq!(get(&app, "/api/health", &old).await?.status(), 200);
            let reset = manage(&app, RESET, &[]).await?;
            assert_eq!(reset.headers()[header::CACHE_CONTROL], "no-store");
            let body = payload(reset, 200).await?;
            let token = body["token"].as_str().context("plaintext in reset response")?;
            assert_eq!(get(&app, "/api/health", &old).await?.status(), 401);
            let health = payload(get(&app, "/api/health", token).await?, 200).await?;
            assert_eq!(health["lan_token_source"], "hash");
            assert!(!health.to_string().contains(token));
            assert!(!fs::read_to_string(lan_token_hash_path())?.contains(token));
            let revoke = manage(&app, REVOKE, &[]).await?;
            assert_eq!(revoke.status(), 204);
            assert_eq!(revoke.headers()[header::CACHE_CONTROL], "no-store");
            assert!(to_bytes(revoke.into_body(), 1).await?.is_empty());
            assert!(!lan_token_hash_path().try_exists()?);
            assert_eq!(get(&app, "/api/health", token).await?.status(), 401);
            Ok(())
        })
    })
}

#[test]
fn remote_v1_routes_and_live_rest_scope() -> Result<()> {
    isolated("remote_v1_routes_and_live_rest_scope", || {
        use respire_app::{auth, lock::LibraryLock, service};
        let profile = service::data_dir();
        let token = reset_lan_token().expect("configure LAN token");
        fs::write(crate::net_rpc::token_path(), LOCAL_TOKEN)?;
        let (password, _, salt, wrapped, nonce) = auth::new_vault_v4()?;
        let session = auth::write_session_json(&json!({
            "user":"lan-fixture", "vault_version":4, "kdf_salt":salt,
            "urk_nonce":nonce, "wrapped_urk":wrapped,
            "addr":"http://[", "token":"fixture-sync-token",
        }))?;
        auth::supply_runtime_session(respire_protocol::credentials::RuntimeUnlock {
            schema_version: respire_protocol::credentials::CREDENTIAL_SCHEMA_V,
            profile: profile.canonicalize()?,
            session_sha256: format!("{:x}", Sha256::digest(fs::read(session)?)),
            instance_id: "fixture".into(),
            generation: 1,
            super_password: Some(password),
            login_password: None,
            legacy_secret: None,
            provider_credentials: Vec::new(),
        })?;
        let (stop, stopped) = mpsc::channel::<()>();
        let (ready, started) = mpsc::channel();
        let worker = thread::spawn(move || -> Result<()> {
            let lock = LibraryLock::acquire(&profile, WAIT)?;
            let (store, _) = service::open_runtime_store(&lock)?;
            let mut dispatch = crate::runtime_http::start_owner_dispatch().context("owner dispatcher")?;
            crate::rpc_serve::mark_http_fixture_ready();
            ready.send(())?;
            while stopped.recv_timeout(Duration::from_millis(5)) == Err(mpsc::RecvTimeoutError::Timeout) {
                dispatch.tick(Some(&store), &lock);
            }
            Ok(())
        });
        let result = (|| {
            started.recv_timeout(WAIT)?;
            run_http(async {
                use futures_util::StreamExt;
                let app = app(LAN, true);
                let mut statuses = Vec::new();
                for (method, path, expected) in [
                    ("GET", "/v1/status/light?space_id=main", 200),
                    ("GET", "/v1/stats", 200),
                    ("GET", "/v1/grants", 200),
                    ("DELETE", "/v1/grants/e3d1e608-fd83-4a9b-bfb8-4a12247006e3", 204),
                    ("GET", "/v1/query-log", 200),
                    ("GET", "/v1/memories/fixture/reviews", 200),
                    ("GET", "/v1/sync/conflicts", 200),
                ] {
                    let bearer = format!("Bearer {token}");
                    for headers in [
                        vec![("authorization", bearer.as_str())],
                        vec![("x-respire-token", token.as_str())],
                        vec![("authorization", bearer.as_str()), ("x-respire-token", token.as_str())],
                    ] {
                        let status = send(&app, (method, path), LAN, &headers, Body::empty()).await?.status();
                        if status != expected {
                            statuses.push((method, path, status));
                        }
                    }
                }
                let _hold = crate::rpc_serve::hold_sync_fixture()?;
                let mut token = token;
                for route in [RESET, REVOKE] {
                    let operation = send(&app, ("POST", "/v1/sync/trigger"), LAN, &[("x-respire-token", &token)], Body::empty()).await?;
                    let receipt = payload(operation, 202).await?;
                    let id = receipt["operation_id"].as_str().context("sync operation id")?;
                    let path = format!("/v1/operations/{id}/events");
                    let stream = get(&app, &path, &token).await?;
                    assert_eq!(stream.status(), 200);
                    let mut frames = stream.into_body().into_data_stream();
                    let frame = tokio::time::timeout(WAIT, frames.next()).await?.context("initial SSE frame")??;
                    assert!(std::str::from_utf8(&frame)?.contains("\"state\":\"pending\""));
                    let reply = manage(&app, route, &[]).await?;
                    if route == RESET {
                        let next = payload(reply, 200).await?;
                        let rotated = next["token"].as_str().context("rotated LAN token")?.to_owned();
                        assert_eq!(get(&app, &path, &token).await?.status(), 401);
                        token = rotated;
                    } else {
                        assert_eq!(reply.status(), 204);
                        assert_eq!(get(&app, &path, &token).await?.status(), 401);
                    }
                    assert!(
                        tokio::time::timeout(WAIT, frames.next()).await?.is_none(),
                        "existing RestScope survived {route:?}"
                    );
                }
                assert!(statuses.is_empty(), "REST routes rejected valid credentials: {statuses:?}");
                Ok(())
            })
        })();
        drop(stop);
        worker.join().expect("owner dispatcher thread")?;
        result
    })
}
