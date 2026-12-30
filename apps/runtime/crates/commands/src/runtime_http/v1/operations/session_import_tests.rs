use super::{json_response, request, send, BOUND, TOKEN};
use anyhow::{Context, Result};
use axum::{http::StatusCode, Router};
use serde_json::json;

pub(super) const TEST: &str =
    "runtime_http::v1::operations::tests::session_import_tests::session_import_on_production_router";

#[test]
fn session_import_on_production_router() -> Result<()> {
    crate::runtime_http::v1::operations::tests::production_router_fixture(TEST)
}

pub(super) async fn check(app: &Router) -> Result<()> {
    assert_eq!(
        request(app, "GET", "/v1/sessions/import/targets?unknown=1", Some(TOKEN)).await?.status(),
        StatusCode::BAD_REQUEST
    );
    let body = json_response(
        request(app, "GET", "/v1/sessions/import/targets", Some(TOKEN)).await?,
        StatusCode::OK,
    )
    .await?;
    let targets = body["targets"].as_array().context("targets array")?;
    let count = body["count"].as_u64().context("count")?;
    let installed = body["installed"].as_u64().context("installed")?;
    assert_eq!(count as usize, targets.len());
    assert!(installed <= count);
    for target in targets {
        assert!(target["id"].is_string());
        assert!(target["name"].is_string());
        assert!(target["installed"].is_boolean());
        assert!(target["roots"].is_array());
    }
    for bad in [
        "/v1/sessions/import/preview?unknown=1",
        "/v1/sessions/import/preview?id=unknown-platform",
        "/v1/sessions/import/preview?since=not-a-date",
        "/v1/sessions/import/preview?limit=0",
        "/v1/sessions/import/preview?limit=2001",
    ] {
        assert_eq!(request(app, "GET", bad, Some(TOKEN)).await?.status(), StatusCode::BAD_REQUEST);
    }
    let preview = json_response(
        request(
            app,
            "GET",
            "/v1/sessions/import/preview?id=aider&since=today&cwd=__respire_test_no_such_dir__&limit=1",
            Some(TOKEN),
        )
        .await?,
        StatusCode::OK,
    )
    .await?;
    let scanned = preview["scanned"].as_u64().context("scanned")?;
    let pending = preview["pending"].as_u64().context("pending")?;
    let skipped = preview["skipped_imported"].as_u64().context("skipped_imported")?;
    let deferred = preview["deferred_by_limit"].as_u64().context("deferred_by_limit")?;
    let by_platform = preview["by_platform"].as_array().context("by_platform")?;
    let sessions = preview["sessions"].as_array().context("sessions")?;
    assert_eq!(pending as usize, sessions.len());
    assert_eq!(pending + skipped + deferred, scanned);
    for entry in by_platform {
        assert!(entry["id"].is_string());
        assert!(entry["count"].is_u64());
    }
    Ok(())
}

pub(super) async fn check_apply(app: &Router) -> Result<()> {
    let profile = respire_app::service::data_dir().canonicalize()?;
    let database = respire_app::service::database_path(&profile)?;
    let owner = respire_app::auth::read_session_json()?["user"].as_str().context("fixture owner")?.to_owned();

    assert_eq!(
        request(app, "POST", "/v1/sessions/import/apply", Some(TOKEN)).await?.status(),
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );
    use tower::ServiceExt as _;
    let empty_json_req = axum::http::Request::builder()
        .method("POST")
        .uri("/v1/sessions/import/apply")
        .header(axum::http::header::HOST, BOUND.to_string())
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("content-type", "application/json")
        .extension(axum::extract::ConnectInfo(crate::network::Peer(BOUND)))
        .body(axum::body::Body::empty())?;
    assert_eq!(
        app.clone()
            .oneshot(empty_json_req)
            .await?
            .status(),
        StatusCode::BAD_REQUEST
    );
    for dup_body in [
        r#"{"id":"codex","id":null}"#,
        r#"{"since":"today","since":"yesterday"}"#,
        r#"{"limit":1,"limit":2000}"#,
    ] {
        let dup_req = axum::http::Request::builder()
            .method("POST")
            .uri("/v1/sessions/import/apply")
            .header(axum::http::header::HOST, BOUND.to_string())
            .header("authorization", format!("Bearer {TOKEN}"))
            .header("content-type", "application/json")
            .extension(axum::extract::ConnectInfo(crate::network::Peer(BOUND)))
            .body(axum::body::Body::from(dup_body))?;
        assert_eq!(app.clone().oneshot(dup_req).await?.status(), StatusCode::BAD_REQUEST);
    }
    let huge_body = format!(r#"{{"id":"{}"}}"#, "a".repeat(65 * 1024));
    let huge_req = axum::http::Request::builder()
        .method("POST")
        .uri("/v1/sessions/import/apply")
        .header(axum::http::header::HOST, BOUND.to_string())
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("content-type", "application/json")
        .extension(axum::extract::ConnectInfo(crate::network::Peer(BOUND)))
        .body(axum::body::Body::from(huge_body))?;
    assert_eq!(app.clone().oneshot(huge_req).await?.status(), StatusCode::PAYLOAD_TOO_LARGE);
    for (path, body) in [
        ("/v1/sessions/import/apply?extra=1", json!({})),
        ("/v1/sessions/import/apply", json!([])),
        ("/v1/sessions/import/apply", json!([null, null, null, null, null])),
        ("/v1/sessions/import/apply", json!(["codex"])),
        ("/v1/sessions/import/apply", json!({"unknown": 1})),
        ("/v1/sessions/import/apply", json!({"limit": 0})),
        ("/v1/sessions/import/apply", json!({"id": null, "limit": null})),
        ("/v1/sessions/import/apply", json!({"id": "unknown-platform"})),
    ] {
        assert_eq!(
            send(app, "POST", path, Some(TOKEN), Some(body)).await?.status(),
            StatusCode::BAD_REQUEST
        );
    }
    let gjc_dir = tempfile::tempdir()?;
    let session_dir = gjc_dir.path().join("gjc/sessions");
    std::fs::create_dir_all(&session_dir)?;
    std::fs::write(
        session_dir.join("sess_http_1.jsonl"),
        concat!(
            "{\"timestamp\":\"2026-12-15T10:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"sess-http-1\",\"cwd\":\"/tmp/http-test\"}}\n",
            "{\"timestamp\":\"2026-12-15T10:00:01Z\",\"type\":\"event_msg\",\"payload\":{\"type\":\"user_message\",\"message\":\"Persistent HTTP session import test\"}}\n"
        ),
    )?;
    struct EnvGuard([(&'static str, Option<std::ffi::OsString>); 3]);
    impl Drop for EnvGuard {
        fn drop(&mut self) {
            for (k, v) in &self.0 {
                match v {
                    Some(val) => std::env::set_var(k, val),
                    None => std::env::remove_var(k),
                }
            }
        }
    }
    let _gjc_env = EnvGuard([
        ("XDG_DATA_HOME", std::env::var_os("XDG_DATA_HOME")),
        ("PI_CONFIG_DIR", std::env::var_os("PI_CONFIG_DIR")),
        ("PI_CODING_AGENT_DIR", std::env::var_os("PI_CODING_AGENT_DIR")),
    ]);
    std::env::set_var("XDG_DATA_HOME", gjc_dir.path());
    std::env::remove_var("PI_CONFIG_DIR");
    std::env::remove_var("PI_CODING_AGENT_DIR");

    let apply_resp = send(
        app,
        "POST",
        "/v1/sessions/import/apply",
        Some(TOKEN),
        Some(json!({"id": "gajae-code", "cwd": "/tmp/http-test", "limit": 10})),
    )
    .await?;
    let apply_status = apply_resp.status();
    let apply_bytes = axum::body::to_bytes(apply_resp.into_body(), 65536).await?;
    anyhow::ensure!(
        apply_status == StatusCode::OK,
        "apply failed with {apply_status}: {}",
        String::from_utf8_lossy(&apply_bytes)
    );
    let applied: serde_json::Value = serde_json::from_slice(&apply_bytes)?;
    assert_eq!(applied["imported"], 1);
    assert_eq!(applied["no_installed_stores"], false);
    assert!(applied["by_platform"].is_array());
    let store = respire_app::transport::local::LocalStore::open_read_only(&database)?;
    let imported: Vec<_> = store.entry_records(false)?.into_iter()
        .filter(|row|row.entry.tags.iter().any(|tag|tag == "session-import")).collect();
    assert_eq!(imported.len(),1,"unique import in captured fixture database {}",database.display());
    let imported = &imported[0];
    assert_eq!(imported.memory.user,owner);
    assert_eq!(imported.entry.user,respire_app::service::current_user());

    let repeated = json_response(
        send(
            app,
            "POST",
            "/v1/sessions/import/apply",
            Some(TOKEN),
            Some(json!({"id": "gajae-code", "cwd": "/tmp/http-test", "limit": 10})),
        )
        .await?,
        StatusCode::OK,
    )
    .await?;
    assert_eq!(repeated["imported"], 0);
    assert!(repeated["skipped_imported"].as_u64().unwrap_or(0) >= 1);

    respire_app::service::set_workspace_mode("readonly")?;
    let ro = send(app, "POST", "/v1/sessions/import/apply", Some(TOKEN), Some(json!({}))).await?;
    respire_app::service::set_workspace_mode("normal")?;
    assert_eq!(ro.status(), StatusCode::FORBIDDEN);
    Ok(())
}
