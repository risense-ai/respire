use super::{json_response, request, send, TOKEN};
use anyhow::{Context, Result};
use axum::{http::StatusCode, Router};
use serde_json::json;

pub(super) async fn check(app: &Router) -> Result<()> {
    assert_eq!(
        request(app, "GET", "/v1/models/engine?unknown=1", Some(TOKEN)).await?.status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        send(app, "PATCH", "/v1/models/engine", Some(TOKEN), Some(json!({}))).await?.status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        send(app, "PATCH", "/v1/models/engine", Some(TOKEN), Some(json!({"engine": "bogus"})))
            .await?
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        send(app, "PATCH", "/v1/models/engine", Some(TOKEN), Some(json!({"model": "bogus"})))
            .await?
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        send(app, "PATCH", "/v1/models/engine", Some(TOKEN), Some(json!({"engine": "gpu"})))
            .await?
            .status(),
        StatusCode::CONFLICT
    );
    let current = json_response(
        request(app, "GET", "/v1/models/engine", Some(TOKEN)).await?,
        StatusCode::OK,
    )
    .await?;
    assert!(current["engine"].is_string());
    assert!(current["model"].is_string());
    assert!(current["variants"].is_array());
    let _ = current.get("active_selection").context("active_selection key")?;

    // POST /v1/models/active/probe router checks (auth, validation, execution)
    assert_eq!(
        send(app, "POST", "/v1/models/active/probe", None, Some(json!({}))).await?.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        send(app, "POST", "/v1/models/active/probe?extra=1", Some(TOKEN), Some(json!({}))).await?.status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        send(app, "POST", "/v1/models/active/probe", Some(TOKEN), Some(json!({"unknown": 1}))).await?.status(),
        StatusCode::BAD_REQUEST
    );
    let probe_resp = send(app, "POST", "/v1/models/active/probe", Some(TOKEN), Some(json!({}))).await?;
    assert!(
        matches!(probe_resp.status(), StatusCode::OK | StatusCode::CONFLICT | StatusCode::SERVICE_UNAVAILABLE),
        "unexpected /v1/models/active/probe status: {}",
        probe_resp.status()
    );

    // POST /v1/index/rebuild router checks (auth, validation, 202 + operation polling/cancel)
    assert_eq!(
        send(app, "POST", "/v1/index/rebuild", None, Some(json!({}))).await?.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        send(app, "POST", "/v1/index/rebuild", Some(TOKEN), Some(json!({"unknown": 1}))).await?.status(),
        StatusCode::BAD_REQUEST
    );
    let rebuild_resp = send(app, "POST", "/v1/index/rebuild", Some(TOKEN), Some(json!({}))).await?;
    if rebuild_resp.status() == StatusCode::ACCEPTED {
        let accepted = json_response(rebuild_resp, StatusCode::ACCEPTED).await?;
        let op_id = accepted["operation_id"].as_str().context("operation_id")?;
        let op_status = request(app, "GET", &format!("/v1/operations/{op_id}"), Some(TOKEN)).await?.status();
        assert_eq!(op_status, StatusCode::OK);
        let cancel_status = request(app, "DELETE", &format!("/v1/operations/{op_id}"), Some(TOKEN)).await?.status();
        assert!(matches!(cancel_status, StatusCode::OK | StatusCode::ACCEPTED | StatusCode::CONFLICT));
    } else {
        assert_eq!(rebuild_resp.status(), StatusCode::CONFLICT);
    }
    Ok(())
}
