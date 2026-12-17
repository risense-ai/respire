use super::{json_response, request, send, TOKEN};
use anyhow::{Context, Result};
use axum::{http::StatusCode, Router};
use serde_json::json;

pub(super) const TEST: &str =
    "runtime_http::v1::operations::tests::memory_share_tests::memory_share_on_production_router";

#[test]
fn memory_share_on_production_router() -> Result<()> {
    crate::runtime_http::v1::operations::tests::production_router_fixture(TEST)
}

pub(super) async fn check(app: &Router) -> Result<()> {
    let _ = share_payload(app, true).await?;
    Ok(())
}

pub(super) async fn check_import(app: &Router) -> Result<()> {
    let (root_id, child_id, payload_str) = share_payload(app, false).await?;

    assert_eq!(
        send(app, "POST", "/v1/memories/share/preview?extra=1", Some(TOKEN), Some(json!({"payload": payload_str}))).await?.status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        send(app, "POST", "/v1/memories/share/preview", Some(TOKEN), Some(json!({"payload": "not-valid-share"}))).await?.status(),
        StatusCode::BAD_REQUEST
    );
    let preview_resp = send(app, "POST", "/v1/memories/share/preview", Some(TOKEN), Some(json!({"payload": payload_str}))).await?;
    let preview_status = preview_resp.status();
    let preview_body: serde_json::Value = serde_json::from_slice(&axum::body::to_bytes(preview_resp.into_body(), 65536).await?)?;
    if preview_status == StatusCode::CONFLICT {
        assert_eq!(preview_body["code"], "index_pending");
    } else {
        assert_eq!(preview_status, StatusCode::OK);
    }

    let dup_payload = respire_app::share::encode(&respire_app::share::SharePayload {
        v: 1,
        kind: "subtree".into(),
        root_title: "Dup".into(),
        created_at: String::new(),
        device: String::new(),
        source_user: String::new(),
        items: vec![
            respire_app::share::ShareItem {
                metadata: Default::default(), unknown_fields: Default::default(),
                supersedes: String::new(), superseded_by: String::new(), see_also: vec![],
                id: "dup".into(), kind: "context".into(), tags: vec![], title: "A".into(),
                content: "Body A".into(), created_at: String::new(), updated_at: String::new(),
                parent_id: String::new(), importance: "trivial".into(),
            },
            respire_app::share::ShareItem {
                metadata: Default::default(), unknown_fields: Default::default(),
                supersedes: String::new(), superseded_by: String::new(), see_also: vec![],
                id: "dup".into(), kind: "context".into(), tags: vec![], title: "B".into(),
                content: "Body B".into(), created_at: String::new(), updated_at: String::new(),
                parent_id: String::new(), importance: "trivial".into(),
            },
        ],
    })?;
    assert_eq!(
        send(app, "POST", "/v1/memories/share/import", Some(TOKEN), Some(json!({"payload": dup_payload, "force": true}))).await?.status(),
        StatusCode::BAD_REQUEST
    );

    let skipped_parent_payload = respire_app::share::encode(&respire_app::share::SharePayload {
        v: 1,
        kind: "subtree".into(),
        root_title: "SkippedParent".into(),
        created_at: String::new(),
        device: String::new(),
        source_user: String::new(),
        items: vec![
            respire_app::share::ShareItem {
                metadata: Default::default(), unknown_fields: Default::default(),
                supersedes: String::new(), superseded_by: String::new(), see_also: vec![],
                id: "p1".into(), kind: "context".into(), tags: vec![], title: "EmptyParent".into(),
                content: "   ".into(), created_at: String::new(), updated_at: String::new(),
                parent_id: String::new(), importance: "trivial".into(),
            },
            respire_app::share::ShareItem {
                metadata: Default::default(), unknown_fields: Default::default(),
                supersedes: String::new(), superseded_by: String::new(), see_also: vec![],
                id: "c1".into(), kind: "context".into(), tags: vec![], title: "LiveChild".into(),
                content: "Child body".into(), created_at: String::new(), updated_at: String::new(),
                parent_id: "p1".into(), importance: "trivial".into(),
            },
        ],
    })?;
    let skipped_res = json_response(
        send(app, "POST", "/v1/memories/share/import", Some(TOKEN), Some(json!({"payload": skipped_parent_payload, "force": true}))).await?,
        StatusCode::OK,
    ).await?;
    assert_eq!(skipped_res["imported"], 1);
    assert_eq!(skipped_res["skipped"], 1);
    assert_eq!(skipped_res["reattached"], 0);
    assert_eq!(skipped_res["orphaned"], 1);

    assert_eq!(
        send(app, "POST", "/v1/memories/share/import", None, Some(json!({"payload": payload_str}))).await?.status(),
        StatusCode::UNAUTHORIZED
    );
    let rev_before = json_response(request(app, "GET", "/v1/memory-revision", Some(TOKEN)).await?, StatusCode::OK).await?;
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
    let rev_after = json_response(request(app, "GET", "/v1/memory-revision", Some(TOKEN)).await?, StatusCode::OK).await?;
    assert_ne!(rev_before["revision"], rev_after["revision"], "primary-space share import must advance memory revision");
    let conflict_resp = send(app, "POST", "/v1/memories/share/import", Some(TOKEN), Some(json!({"payload": payload_str}))).await?;
    let conflict_body = json_response(conflict_resp, StatusCode::CONFLICT).await?;
    assert!(
        matches!(conflict_body["code"].as_str(), Some("share_import_conflict" | "index_pending")),
        "unexpected 409 code on duplicate share import: {}",
        conflict_body["code"]
    );

    respire_app::service::set_workspace_mode("readonly")?;
    let ro = send(app, "POST", "/v1/memories/share/import", Some(TOKEN), Some(json!({"payload": payload_str, "force": true}))).await?;
    respire_app::service::set_workspace_mode("normal")?;
    assert_eq!(ro.status(), StatusCode::FORBIDDEN);

    for id in [child_id, root_id] {
        assert_eq!(request(app, "DELETE", &format!("/v1/memories/{id}"), Some(TOKEN)).await?.status(), StatusCode::NO_CONTENT);
    }
    Ok(())
}

async fn share_payload(app: &Router, cleanup: bool) -> Result<(String, String, String)> {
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
    if cleanup {
        for id in [&child_id, &root_id] {
            assert_eq!(request(app, "DELETE", &format!("/v1/memories/{id}"), Some(TOKEN)).await?.status(), StatusCode::NO_CONTENT);
        }
    }
    Ok((root_id, child_id, payload_str))
}
