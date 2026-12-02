#![cfg(test)]
use super::lan_auth_support::{
    app, get, isolated, manage, payload, run_http, send, LAN, LOCAL_TOKEN, LOOPBACK, RESET, REVOKE,
    WAIT,
};
use super::super::lan_auth::reset_lan_token;
use anyhow::{Context, Result};
use axum::body::Body;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{fs, sync::mpsc, thread, time::Duration};

#[test]
fn remote_v1_routes_and_live_rest_scope() -> Result<()> {
    isolated(module_path!(), "remote_v1_routes_and_live_rest_scope", || {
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
                // Loopback-only listener with a LAN hash but no local runtime/token must not report openapi.v1.
                fs::remove_file(crate::net_rpc::token_path())?;
                reset_lan_token().expect("configure LAN token for health check");
                let loopback_app = super::lan_auth_support::app(LOOPBACK, false);
                let health = payload(send(&loopback_app, ("GET", "/v1/health"), LOOPBACK, &[], Body::empty()).await?, 200).await?;
                let caps = health["capabilities"].as_array().context("v1 health capabilities")?;
                assert!(!caps.iter().any(|cap| cap == "openapi.v1"), "unexpected openapi.v1: {caps:?}");
                Ok(())
            })
        })();
        drop(stop);
        worker.join().expect("owner dispatcher thread")?;
        result
    })
}
