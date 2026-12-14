use super::{json_response, request, send, TOKEN};
use anyhow::{Context, Result};
use axum::{http::StatusCode, Router};
use serde_json::json;

pub(super) async fn check(app: &Router) -> Result<()> {
    assert_eq!(request(app, "GET", "/v1/memories/share", Some(TOKEN)).await?.status(), StatusCode::BAD_REQUEST);
    assert_eq!(request(app, "GET", "/v1/memories/share?root=nonexistent-id", Some(TOKEN)).await?.status(), StatusCode::NOT_FOUND);
    let root = json_response(send(app, "POST", "/v1/memories", Some(TOKEN), Some(json!({
        "title": "Share Root",
        "content": "Share root body",
        "kind": "context",
        "importance": "important"
    }))).await?, StatusCode::CREATED).await?;
    let root_id = root["id"].as_str().context("root id")?.to_owned();
    let child = json_response(send(app, "POST", "/v1/memories", Some(TOKEN), Some(json!({
        "title": "Share Child",
        "content": "Share child body",
        "kind": "context",
        "importance": "trivial",
        "parent_id": root_id
    }))).await?, StatusCode::CREATED).await?;
    let child_id = child["id"].as_str().context("child id")?.to_owned();
    let shared = json_response(
        request(app, "GET", &format!("/v1/memories/share?root={root_id}"), Some(TOKEN)).await?,
        StatusCode::OK,
    ).await?;
    assert_eq!(shared["root"], "Share Root");
    assert_eq!(shared["count"], 2);
    assert!(shared["chars"].as_u64().unwrap_or(0) > 0);
    assert!(shared["prompt_chars"].as_u64().unwrap_or(0) > 0);
    assert!(!shared["prompt"].as_str().unwrap_or("").is_empty());
    assert!(!shared["payload"].as_str().unwrap_or("").is_empty());
    for id in [child_id, root_id] {
        assert_eq!(request(app, "DELETE", &format!("/v1/memories/{id}"), Some(TOKEN)).await?.status(), StatusCode::NO_CONTENT);
    }
    Ok(())
}
