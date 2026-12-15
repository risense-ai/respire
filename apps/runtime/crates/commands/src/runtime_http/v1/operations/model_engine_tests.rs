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
    Ok(())
}
