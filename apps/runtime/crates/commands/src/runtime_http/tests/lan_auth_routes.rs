#![cfg(test)]
use super::super::{bind_runtime_with_lan, lan_auth::*};
use super::lan_auth_support::{
    app, get, isolated, manage, payload, run_http, send, ENV_TOKEN, LAN, LOCAL_TOKEN, LOOPBACK,
    RESET, REVOKE, TOKEN_ENV, WRONG,
};
use crate::network::{ConnectionPeer, Listener};
use anyhow::{Context, Result};
use axum::{
    body::{to_bytes, Body, Bytes},
    http::{header, StatusCode},
};
use serde_json::{json, Value};
use std::{fs, net::SocketAddr, sync::{atomic::{AtomicBool, Ordering}, Arc}};

#[test]
fn binding_loopback_health_and_probe_mode_mismatch() -> Result<()> {
    isolated(module_path!(), "binding_loopback_health_and_probe_mode_mismatch", || {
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
                let server = tokio::spawn(async move {
                    axum::serve(listener, app(addr, allow_lan).into_make_service_with_connect_info::<ConnectionPeer>()).await
                });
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
fn readiness_requires_current_loopback_bearer() -> Result<()> {
    use crate::rpc_serve::StoreState;
    isolated(module_path!(), "readiness_requires_current_loopback_bearer", || {
        run_http(async {
            crate::rpc_serve::mark_http_fixture_ready();
            std::env::set_var(TOKEN_ENV, ENV_TOKEN);
            let app = app(LOOPBACK, true);
            let route = ("GET", "/v1/health");
            let auth = format!("Bearer {ENV_TOKEN}");
            let headers = [("authorization", auth.as_str())];
            for (state, local, migration, sync) in [
                (StoreState::Uninitialized, "uninitialized", "unknown", "unavailable"),
                (StoreState::LockedLegacy, "locked", "required", "unavailable"),
                (StoreState::Unavailable, "unavailable", "unknown", "unavailable"),
                (StoreState::Structured, "ready", "none", "unbound"),
            ] {
                if state == StoreState::Structured {
                    let lock = respire_app::lock::LibraryLock::try_acquire(&respire_app::service::data_dir())?;
                    respire_app::service::create_local_library(&lock)?;
                }
                state.publish();
                let public = payload(send(&app, route, LOOPBACK, &[], Body::empty()).await?, 200).await?;
                assert!(public["capabilities"].as_array().context("flags")?.iter().any(|v| v == "readiness.v1"));
                assert!(public.get("readiness").is_none());
                let health = payload(send(&app, route, LOOPBACK, &headers, Body::empty()).await?, 200).await?;
                assert_eq!(health["readiness"], json!({"local":local,"migration":migration,"sync":sync}));
                assert_eq!(health["store_ready"], local == "ready");
            }
            let root = respire_app::service::data_dir();
            assert!(!root.join("session.json").try_exists()?);
            let local = payload(send(&app, route, LOOPBACK, &headers, Body::empty()).await?, 200).await?;
            assert!(local["account_id"].is_string());
            fs::write(root.join("session.json"), br#"{"user":"other"}"#)?;
            let changed = payload(send(&app, route, LOOPBACK, &headers, Body::empty()).await?, 200).await?;
            assert_eq!(changed["readiness"]["sync"], "unbound");
            assert_eq!(changed["account_id"], local["account_id"]);
            for malformed in ["{", "null", "[]"] {
                fs::write(root.join("session.json"), malformed)?;
                let offline = payload(send(&app, route, LOOPBACK, &headers, Body::empty()).await?, 200).await?;
                assert_eq!(offline["readiness"]["local"], "ready");
                assert_eq!(offline["readiness"]["sync"], "unbound");
                assert_eq!(offline["account_id"], local["account_id"]);
            }
            fs::remove_file(root.join("session.json"))?;
            let connection = rusqlite::Connection::open(respire_app::service::database_path(&root)?)?;
            let receipt: String = connection.query_row(
                "SELECT value FROM meta WHERE key='preview.store.scope.v1'", [], |row| row.get(0),
            )?;
            let mut foreign: Value = serde_json::from_str(&receipt)?;
            foreign["scope"]["owner"] = json!("different-owner");
            connection.execute("UPDATE meta SET value=? WHERE key='preview.store.scope.v1'", [foreign.to_string()])?;
            assert!(respire_app::auth::profile_identity(&root).is_err());
            connection.execute("UPDATE meta SET value=? WHERE key='preview.store.scope.v1'", [&receipt])?;
            drop(connection);
            let restored = payload(send(&app, route, LOOPBACK, &headers, Body::empty()).await?, 200).await?;
            assert_eq!(restored["account_id"], local["account_id"]);
            assert_eq!(restored["readiness"], local["readiness"]);
            let replacement = root.join("different-owner");
            fs::create_dir(&replacement)?;
            respire_app::service::install_runtime_profile(replacement);
            let mismatch = payload(send(&app, route, LOOPBACK, &headers, Body::empty()).await?, 503).await?;
            assert!(mismatch.get("readiness").is_none());
            assert!(mismatch.get("account_id").is_none());
            std::env::set_var(TOKEN_ENV, WRONG);
            let stale = payload(send(&app, route, LOOPBACK, &headers, Body::empty()).await?, 200).await?;
            assert!(stale.get("readiness").is_none());
            assert!(stale.get("account_id").is_none());
            Ok(())
        })
    })
}

#[test]
fn remote_credentials_and_connection_headers() -> Result<()> {
    isolated(module_path!(), "remote_credentials_and_connection_headers", || {
        run_http(async {
            std::env::set_var(TOKEN_ENV, ENV_TOKEN);
            assert!(crate::host_hooks::install(crate::host_hooks::HostHooks {
                mcp_http_response: Some(crate::runtime_mcp::http_response),
                ..Default::default()
            }));
            crate::rpc_serve::mark_http_fixture_ready();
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
                let response = send(&app, ("GET", "/v1/health"), LAN, &headers, Body::empty()).await?;
                let status = response.status();
                if status == StatusCode::OK {
                    let health = payload(response, 200).await?;
                    assert!(health.get("readiness").is_none());
                    assert!(!health["capabilities"].as_array().context("flags")?.iter().any(|v| v == "readiness.v1"));
                }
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
    isolated(module_path!(), "remote_host_operations_are_forbidden", || {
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
            let login = ("POST", "/v1/host/transactions/login");
            for headers in [&[][..], &[("authorization", auth.as_str())][..]] {
                let reply = send(&app, login, LAN, headers, Body::empty()).await?;
                assert_eq!(payload(reply, 403).await?["code"], "loopback_required");
            }
            let reply = send(&app, login, LOOPBACK, &[], Body::empty()).await?;
            assert_eq!(reply.status(), 401);
            let lan_headers = [("authorization", auth.as_str())];
            for path in ["/api/rpc", "/rpc"] {
                for method in ["runtime.stop", "core_config.read", "core_config.validate", "core_config.apply", "cli.exec", "model.configure"] {
                    let body = json!({"v":1,"id":"fixture","method":method});
                    let reply = send(&app, ("POST", path), LAN, &[("authorization", &auth)], Body::from(body.to_string())).await?;
                    assert_eq!(payload(reply, 403).await?["error"], "loopback required", "{path} {method}");
                }
                for method in ["cli.exec", "model.configure", "runtime.status"] {
                    let (local, headers) = if method == "runtime.status" {
                        (LAN, &lan_headers[..])
                    } else {
                        (LOOPBACK, &[][..])
                    };
                    let body = json!({"v":1,"id":"fixture","method":method});
                    let reply = send(&app, ("POST", path), local, headers, Body::from(body.to_string())).await?;
                    assert_eq!(
                        payload(reply, 400).await?["error"],
                        "runtime worker is not running",
                        "{path} {method}"
                    );
                }
            }
            Ok(())
        })
    })
}

#[test]
fn mcp_request_carries_lan_scope_and_policy() -> Result<()> {
    isolated(module_path!(), "mcp_request_carries_lan_scope_and_policy", || {
        fn inspect(request: crate::host_hooks::McpHttpIn) -> crate::host_hooks::HttpReply {
            let value = json!({
                "lan_fp":request.lan_fp,
                "scope":request.expected_scope,
                "status_allowed":request.policy.allowed("memory_status"),
                "remember_allowed":request.policy.allowed("memory_remember"),
            });
            (200, "application/json", value.to_string().into_bytes())
        }
        assert!(crate::host_hooks::install(crate::host_hooks::HostHooks {
            mcp_http_response: Some(inspect), ..Default::default()
        }));
        std::env::set_var(TOKEN_ENV, ENV_TOKEN);
        std::env::remove_var("RSRS_MCP_ALLOW");
        std::env::remove_var("RSRS_MCP_DENY");
        std::env::set_var("RSRS_MCP_ALLOW_TOOLS", "memory_status");
        std::env::set_var("RSRS_MCP_DENY_TOOLS", "memory_remember");
        run_http(async {
            let app = app(LAN, true);
            let auth = format!("Bearer {ENV_TOKEN}");
            let scope = json!({"account_id":"account", "instance_id":"instance", "generation":7});
            let encoded = scope.to_string();
            let headers = [("authorization", auth.as_str()), ("x-respire-expected-scope", encoded.as_str())];
            let response = send(&app, ("POST", "/mcp"), LAN, &headers, Body::from("{}")).await?;
            let value = payload(response, 200).await?;
            assert_eq!(value["scope"], scope);
            assert_eq!(value["lan_fp"], json!(verify_lan_token(ENV_TOKEN)));
            assert_eq!(value["status_allowed"], json!({"Ok":true}));
            assert!(value["remember_allowed"].get("Err").is_some());
            for invalid in ["", "null", "{}", "not-json"] {
                let headers = [("authorization", auth.as_str()), ("x-respire-expected-scope", invalid)];
                let response = send(&app, ("POST", "/mcp"), LAN, &headers, Body::from("{}")).await?;
                assert_eq!(response.status(), 400, "{invalid}");
            }
            let duplicate = [headers[0], headers[1], headers[1]];
            assert_eq!(send(&app, ("POST", "/mcp"), LAN, &duplicate, Body::from("{}")).await?.status(), 400);
            let local = send(&app, ("POST", "/mcp"), LOOPBACK, &[], Body::from("{}")).await?;
            let value = payload(local, 200).await?;
            assert!(value["lan_fp"].is_null());
            assert!(value["scope"].is_null());
            for name in ["X-Respire-Mcp-Allow", "X-Respire-Mcp-Deny"] {
                for invalid in ["", "memory_status,", "memory_status,,memory_list", "unknown_tool"] {
                    let response = send(&app, ("POST", "/mcp"), LOOPBACK, &[(name, invalid)], Body::from("{}")).await?;
                    assert_eq!(response.status(), 400, "{name} = {invalid}");
                }
                let duplicate = [(name, "memory_status"), (name, "memory_list")];
                let response = send(&app, ("POST", "/mcp"), LOOPBACK, &duplicate, Body::from("{}")).await?;
                assert_eq!(response.status(), 400);
            }
            let narrowed = [("X-Respire-Mcp-Allow", "memory_list")];
            let response = send(&app, ("POST", "/mcp"), LOOPBACK, &narrowed, Body::from("{}")).await?;
            assert_eq!(payload(response, 200).await?["status_allowed"], json!({"Ok":false}));
            let denied = [("X-Respire-Mcp-Allow", "*"), ("X-Respire-Mcp-Deny", "memory_status")];
            let response = send(&app, ("POST", "/mcp"), LOOPBACK, &denied, Body::from("{}")).await?;
            assert!(payload(response, 200).await?["status_allowed"].get("Err").is_some());
            std::env::set_var("RSRS_MCP_ALLOW", "memory_list");
            let wider = [headers[0], ("X-Respire-Mcp-Allow", "*,memory_status")];
            let response = send(&app, ("POST", "/mcp"), LAN, &wider, Body::from("{}")).await?;
            assert_eq!(payload(response, 200).await?["status_allowed"], json!({"Ok":false}));
            std::env::set_var("RSRS_MCP_ALLOW", "invalid_tool");
            assert_eq!(send(&app, ("POST", "/mcp"), LAN, &headers, Body::from("{}")).await?.status(), 400);
            Ok(())
        })
    })
}

#[test]
fn loopback_unlock_accepts_file_and_environment_bearers() -> Result<()> {
    isolated(module_path!(), "loopback_unlock_accepts_file_and_environment_bearers", || {
        run_http(async {
            let lan_token = reset_lan_token().expect("configure LAN token");
            fs::write(crate::net_rpc::token_path(), LOCAL_TOKEN)?;
            std::env::set_var(TOKEN_ENV, format!("  {ENV_TOKEN}  "));
            let app = app(LOOPBACK, true);
            let route = ("POST", "/api/runtime/unlock");
            for token in [LOCAL_TOKEN, ENV_TOKEN] {
                let auth = format!("Bearer {token}");
                let reply = send(&app, route, LOOPBACK, &[("authorization", &auth)], Body::from("{}")).await?;
                assert_eq!(payload(reply, 409).await?["error"], "runtime_unlock_failed");
                let duplicate = [("authorization", auth.as_str()); 2];
                let reply = send(&app, route, LOOPBACK, &duplicate, Body::empty()).await?;
                assert_eq!(reply.status(), 401);
            }
            let wrong = format!("Bearer {WRONG}");
            let reply = send(&app, route, LOOPBACK, &[("authorization", &wrong)], Body::empty()).await?;
            assert_eq!(reply.status(), 401);
            for route in [RESET, REVOKE] {
                let auth = format!("Bearer {ENV_TOKEN}");
                let reply = send(&app, route, LOOPBACK, &[("authorization", &auth)], Body::empty()).await?;
                assert_eq!(reply.status(), 401);
                assert_eq!(payload(manage(&app, route, &[]).await?, 409).await?["error"], "lan_token_managed_by_env");
            }
            std::env::remove_var(TOKEN_ENV);
            fs::remove_file(crate::net_rpc::token_path())?;
            let hash_token = format!("Bearer {lan_token}");
            let reply = send(&app, route, LOOPBACK, &[("authorization", &hash_token)], Body::empty()).await?;
            assert_eq!(reply.status(), 401);
            Ok(())
        })
    })
}

#[test]
fn local_management_auth_csrf_conflict_and_hot_rotation() -> Result<()> {
    isolated(module_path!(), "local_management_auth_csrf_conflict_and_hot_rotation", || {
        run_http(async {
            let old = reset_lan_token().expect("configure LAN token");
            fs::write(crate::net_rpc::token_path(), LOCAL_TOKEN)?;
            let app = app(LOOPBACK, true);
            for route in [RESET, REVOKE] {
                for headers in [vec![], vec![("x-respire-token", LOCAL_TOKEN)], vec![("authorization", "Bearer wrong")]] {
                    let denied = send(&app, route, LOOPBACK, &headers, Body::empty()).await?;
                    assert_eq!(denied.status(), 401);
                    assert_eq!(denied.headers()[header::CACHE_CONTROL], "no-store");
                }
                let origin = format!("http://{LOOPBACK}");
                for header in [("origin", origin.as_str()), ("cookie", "fixture=1")] {
                    let reply = manage(&app, route, &[header]).await?;
                    assert_eq!(reply.headers()[header::CACHE_CONTROL], "no-store");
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
fn revoked_token_during_body_stream_is_rejected_before_dispatch() -> Result<()> {
    isolated(module_path!(), "revoked_token_during_body_stream_is_rejected_before_dispatch", || {
        run_http(async {
            let app = app(LAN, true);
            for (method, path) in [("POST", "/mcp"), ("POST", "/api/rpc"), ("GET", "/v1/health")] {
                let token_now = reset_lan_token().expect("reset LAN token before streaming");
                let polled = Arc::new(AtomicBool::new(false));
                let revoked = Arc::new(AtomicBool::new(false));
                let polled_flag = Arc::clone(&polled);
                let revoked_flag = Arc::clone(&revoked);
                let mut sent = false;
                let stream = Body::from_stream(futures_util::stream::poll_fn(move |_| {
                    if sent {
                        std::task::Poll::Ready(None)
                    } else {
                        sent = true;
                        polled_flag.store(true, Ordering::Release);
                        revoked_flag.store(revoke_lan_token().is_ok(), Ordering::Release);
                        std::task::Poll::Ready(Some(Ok::<Bytes, std::io::Error>(Bytes::from_static(br#"{"v":1,"id":"fixture","method":"runtime.status"}"#))))
                    }
                }));
                let reply = send(&app, (method, path), LAN, &[("x-respire-token", &token_now)], stream).await?;
                assert!(polled.load(Ordering::Acquire), "stream body was not polled for {path}");
                assert!(revoked.load(Ordering::Acquire), "revoke_lan_token failed for {path}");
                assert_eq!(reply.status(), 401, "{method} {path}");
            }
            Ok(())
        })
    })
}
