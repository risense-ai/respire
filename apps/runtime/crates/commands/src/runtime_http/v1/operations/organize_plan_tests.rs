use super::{json_response, request, TOKEN};
use anyhow::Result;
use axum::{http::StatusCode, Router};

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
    Ok(())
}
