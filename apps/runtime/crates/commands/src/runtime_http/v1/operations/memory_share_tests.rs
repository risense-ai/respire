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
    let payload_str = shared["payload"].as_str().context("share payload")?.to_owned();
    assert!(!payload_str.is_empty());

    assert_eq!(
        send(app, "POST", "/v1/memories/share/preview?extra=1", Some(TOKEN), Some(json!({"payload": payload_str}))).await?.status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        send(app, "POST", "/v1/memories/share/preview", Some(TOKEN), Some(json!({"payload": "not-valid-share"}))).await?.status(),
        StatusCode::BAD_REQUEST
    );
    let preview_resp = send(app, "POST", "/v1/memories/share/preview", Some(TOKEN), Some(json!({"payload": payload_str}))).await?;
    assert!(matches!(preview_resp.status(), StatusCode::OK | StatusCode::CONFLICT));

    assert_eq!(
        send(app, "POST", "/v1/memories/share/import", Some(TOKEN), Some(json!({"payload": payload_str, "parent": "nonexistent-parent"}))).await?.status(),
        StatusCode::NOT_FOUND
    );
    let import_resp = send(app, "POST", "/v1/memories/share/import", Some(TOKEN), Some(json!({"payload": payload_str, "parent": root_id, "title": "Custom Imported Root"}))).await?;
    let import_status = import_resp.status();
    let import_bytes = axum::body::to_bytes(import_resp.into_body(), 65536).await?;
    anyhow::ensure!(import_status == StatusCode::OK, "share import failed: {import_status} {}", String::from_utf8_lossy(&import_bytes));
    let imported: serde_json::Value = serde_json::from_slice(&import_bytes)?;
    assert_eq!(imported["root_title"], "Custom Imported Root");
    assert_eq!(imported["imported"], 2);

    respire_app::service::set_workspace_mode("readonly")?;
    let ro = send(app, "POST", "/v1/memories/share/import", Some(TOKEN), Some(json!({"payload": payload_str, "force": true}))).await?;
    respire_app::service::set_workspace_mode("normal")?;
    assert_eq!(ro.status(), StatusCode::FORBIDDEN);

    for id in [child_id, root_id] {
        assert_eq!(request(app, "DELETE", &format!("/v1/memories/{id}"), Some(TOKEN)).await?.status(), StatusCode::NO_CONTENT);
    }
    Ok(())
}
