//! Assertions for /v1/memory-revision and /v1/doctor diagnostic endpoints.
use super::*;

pub(super) async fn check(app: &Router) -> Result<()> {
    let health = json_response(
        request(app, "GET", "/v1/health", Some(TOKEN)).await?,
        StatusCode::OK,
    )
    .await?;
    assert!(health["capabilities"]
        .as_array()
        .context("capabilities array")?
        .iter()
        .any(|c| c == "diagnostics.v1"));

    let rev = json_response(
        request(app, "GET", "/v1/memory-revision", Some(TOKEN)).await?,
        StatusCode::OK,
    )
    .await?;
    assert!(rev["profile"].as_str().is_some_and(|s| !s.is_empty()));
    assert!(rev["revision"].is_string());
    assert_eq!(
        request(app, "GET", "/v1/memory-revision?extra=1", Some(TOKEN))
            .await?
            .status(),
        StatusCode::BAD_REQUEST
    );

    let doc = json_response(
        request(app, "GET", "/v1/doctor", Some(TOKEN)).await?,
        StatusCode::OK,
    )
    .await?;
    assert_eq!(doc["command"], json!("doctor"));
    assert!(doc["items"].is_array());
    assert!(doc["summary"].is_object());
    assert!(doc["details"].is_object());
    if doc["status"] == "fail" {
        assert!(!doc["errors"].as_array().context("errors array")?.is_empty());
    }
    assert_eq!(
        request(app, "GET", "/v1/doctor?remote=invalid", Some(TOKEN))
            .await?
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        request(app, "GET", "/v1/doctor?unknown=1", Some(TOKEN))
            .await?
            .status(),
        StatusCode::BAD_REQUEST
    );

    assert!(health["capabilities"]
        .as_array()
        .context("capabilities array")?
        .iter()
        .any(|c| c == "capabilities.v1.read"));

    let caps = json_response(
        request(app, "GET", "/v1/capabilities", Some(TOKEN)).await?,
        StatusCode::OK,
    )
    .await?;
    assert_eq!(caps["schema_version"], json!(1));
    assert!(caps["cli_version"].as_str().is_some_and(|s| !s.is_empty()));
    assert!(caps["capabilities"].is_object());
    assert_eq!(
        request(app, "GET", "/v1/capabilities?extra=1", Some(TOKEN))
            .await?
            .status(),
        StatusCode::BAD_REQUEST
    );

    Ok(())
}
