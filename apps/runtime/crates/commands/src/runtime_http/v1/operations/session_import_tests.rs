use super::{json_response, request, TOKEN};
use anyhow::{Context, Result};
use axum::{http::StatusCode, Router};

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
    Ok(())
}
