use super::{json_response, request, send, TOKEN};
use anyhow::{Context, Result};
use axum::{http::StatusCode, Router};
use serde_json::json;

pub(super) async fn check(app: &Router) -> Result<()> {
    assert_eq!(
        request(app, "GET", "/v1/memories/export?unknown=1", Some(TOKEN)).await?.status(),
        StatusCode::BAD_REQUEST
    );
    let created = json_response(
        send(
            app,
            "POST",
            "/v1/memories",
            Some(TOKEN),
            Some(json!({
                "title": "Export Sample",
                "content": "Export sample content",
                "kind": "context",
                "importance": "trivial"
            })),
        )
        .await?,
        StatusCode::CREATED,
    )
    .await?;
    let id = created["id"].as_str().context("created id")?.to_owned();
    let exported = json_response(
        request(app, "GET", "/v1/memories/export", Some(TOKEN)).await?,
        StatusCode::OK,
    )
    .await?;
    let items = exported["items"].as_array().context("items array")?;
    assert_eq!(exported["exported"].as_u64(), Some(items.len() as u64));
    assert!(items.iter().any(|item| item["id"] == id && item["content"] == "Export sample content"));
    assert_eq!(
        request(app, "DELETE", &format!("/v1/memories/{id}"), Some(TOKEN)).await?.status(),
        StatusCode::NO_CONTENT
    );
    Ok(())
}
