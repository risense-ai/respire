use super::{json_response, request, send, BOUND, TOKEN};
use anyhow::Result;
use axum::{http::StatusCode, Router};
use serde_json::json;
use tower::ServiceExt as _;

pub(super) const TEST: &str =
    "runtime_http::v1::operations::tests::organize_plan_tests::organize_classify_on_production_router";

#[test]
fn organize_classify_on_production_router() -> Result<()> {
    crate::runtime_http::v1::operations::tests::production_router_fixture(TEST)
}

pub(super) async fn check(app: &Router) -> Result<()> {
    assert_eq!(
        request(app, "GET", "/v1/organize/classify/plan?unknown=1", Some(TOKEN)).await?.status(),
        StatusCode::BAD_REQUEST
    );
    let plan = json_response(
        request(app, "GET", "/v1/organize/classify/plan", Some(TOKEN)).await?,
        StatusCode::OK,
    )
    .await?;
    assert_eq!(plan["mode"], "preview");
    assert_eq!(plan["dry_run"], false);
    assert!(plan["ops"].is_array());
    assert!(plan["warnings"].is_array());
    assert_eq!(plan["applied"], 0);
    assert_eq!(plan["summary"]["dry_run"], true);

    assert_eq!(
        request(app, "POST", "/v1/organize/classify", Some(TOKEN)).await?.status(),
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );
    let empty_req = axum::http::Request::builder()
        .method("POST")
        .uri("/v1/organize/classify")
        .header(axum::http::header::HOST, BOUND.to_string())
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("content-type", "application/json")
        .extension(axum::extract::ConnectInfo(crate::network::Peer(BOUND)))
        .body(axum::body::Body::empty())?;
    assert_eq!(app.clone().oneshot(empty_req).await?.status(), StatusCode::BAD_REQUEST);

    for (path, body) in [
        ("/v1/organize/classify?extra=1", json!({})),
        ("/v1/organize/classify", json!([])),
        ("/v1/organize/classify", json!({"unknown": 1})),
        ("/v1/organize/classify", json!({"limit": 0})),
        ("/v1/organize/classify", json!({"limit": null})),
        ("/v1/organize/classify", json!({"backend": null})),
        ("/v1/organize/classify", json!({"auto": null})),
        ("/v1/organize/classify", json!({"root": null, "auto": true})),
        ("/v1/organize/classify", json!({"backend": "invalid"})),
    ] {
        assert_eq!(
            send(app, "POST", path, Some(TOKEN), Some(body)).await?.status(),
            StatusCode::BAD_REQUEST
        );
    }
    let dup_req = axum::http::Request::builder()
        .method("POST")
        .uri("/v1/organize/classify")
        .header(axum::http::header::HOST, BOUND.to_string())
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("content-type", "application/json")
        .extension(axum::extract::ConnectInfo(crate::network::Peer(BOUND)))
        .body(axum::body::Body::from(r#"{"limit":1,"limit":10}"#))?;
    assert_eq!(app.clone().oneshot(dup_req).await?.status(), StatusCode::BAD_REQUEST);

    let huge_req = axum::http::Request::builder()
        .method("POST")
        .uri("/v1/organize/classify")
        .header(axum::http::header::HOST, BOUND.to_string())
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("content-type", "application/json")
        .extension(axum::extract::ConnectInfo(crate::network::Peer(BOUND)))
        .body(axum::body::Body::from(format!(r#"{{"root":"{}"}}"#, "a".repeat(65 * 1024))))?;
    assert_eq!(app.clone().oneshot(huge_req).await?.status(), StatusCode::PAYLOAD_TOO_LARGE);

    assert_eq!(
        send(app, "POST", "/v1/organize/classify", Some(TOKEN), Some(json!({"root": "nonexistent-root"}))).await?.status(),
        StatusCode::NOT_FOUND
    );
    let unconf = send(app, "POST", "/v1/organize/classify", Some(TOKEN), Some(json!({}))).await?;
    assert_eq!(unconf.status(), StatusCode::CONFLICT);

    assert_eq!(
        send(app, "POST", "/v1/organize/classify", None, Some(json!({}))).await?.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        send(app, "POST", "/v1/organize/classify", Some(TOKEN), Some(json!({"space_id": "nonexistent-space"}))).await?.status(),
        StatusCode::NOT_FOUND
    );
    respire_app::service::set_workspace_mode("readonly")?;
    let ro = send(app, "POST", "/v1/organize/classify", Some(TOKEN), Some(json!({"auto": true}))).await?;
    respire_app::service::set_workspace_mode("normal")?;
    assert_eq!(ro.status(), StatusCode::FORBIDDEN);
    Ok(())
}
