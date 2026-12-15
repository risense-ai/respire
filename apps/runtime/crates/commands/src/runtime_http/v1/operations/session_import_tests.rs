use super::{json_response, request, send, TOKEN};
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

    assert_eq!(
        request(app, "POST", "/v1/sessions/import/apply", Some(TOKEN)).await?.status(),
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );
    for (path, body) in [
        ("/v1/sessions/import/apply?extra=1", json!({})),
        ("/v1/sessions/import/apply", json!({"unknown": 1})),
        ("/v1/sessions/import/apply", json!({"limit": 0})),
        ("/v1/sessions/import/apply", json!({"id": "unknown-platform"})),
    ] {
        assert_eq!(
            send(app, "POST", path, Some(TOKEN), Some(body)).await?.status(),
            StatusCode::BAD_REQUEST
        );
    }
    let applied = json_response(
        send(
            app,
            "POST",
            "/v1/sessions/import/apply",
            Some(TOKEN),
            Some(json!({"id": "aider", "since": "today", "cwd": "__respire_test_no_such_dir__", "limit": 1})),
        )
        .await?,
        StatusCode::OK,
    )
    .await?;
    assert!(applied["imported"].is_u64());
    assert!(applied["scanned"].is_u64());
    assert!(applied["no_installed_stores"].is_boolean());
    assert!(applied["by_platform"].is_array());

    respire_app::service::set_workspace_mode("readonly")?;
    let ro = send(app, "POST", "/v1/sessions/import/apply", Some(TOKEN), Some(json!({}))).await?;
    respire_app::service::set_workspace_mode("normal")?;
    assert_eq!(ro.status(), StatusCode::FORBIDDEN);
    Ok(())
}
