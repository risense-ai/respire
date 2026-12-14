//! Assertions for /v1/organize/duplicates and /v1/organize/tree-cure endpoints.
use super::*;

pub(super) async fn check(app: &Router) -> Result<()> {
    let dups = json_response(
        request(app, "GET", "/v1/organize/duplicates?min=0.8&top=10", Some(TOKEN)).await?,
        StatusCode::OK,
    )
    .await?;
    assert!(dups["clusters"].is_array());
    assert!(dups["total"].is_u64());
    let obj = dups.as_object().context("duplicates object")?;
    for key in ["total", "roots", "orphans", "max_depth", "clusters", "settled"] {
        assert!(obj.contains_key(key), "missing key {key}");
    }
    assert_eq!(obj.len(), 6);

    let cure = json_response(
        request(app, "GET", "/v1/organize/tree-cure?top=10&min=0.5", Some(TOKEN)).await?,
        StatusCode::OK,
    )
    .await?;
    assert!(cure["roots"].is_array());
    assert!(cure["suggests"].is_array());

    for ok in [
        "/v1/organize/duplicates?min=0",
        "/v1/organize/duplicates?min=1",
        "/v1/organize/duplicates?min=-0",
        "/v1/organize/tree-cure?min=0",
        "/v1/organize/tree-cure?min=1",
        "/v1/organize/tree-cure?min=-0",
    ] {
        assert_eq!(
            request(app, "GET", ok, Some(TOKEN)).await?.status(),
            StatusCode::OK,
            "{ok}"
        );
    }

    for bad in [
        "/v1/organize/duplicates?min=-0.1",
        "/v1/organize/duplicates?min=1.00000001",
        "/v1/organize/duplicates?min=-1e-50",
        "/v1/organize/duplicates?min=1.0000000596046447753906251",
        "/v1/organize/duplicates?min=1.5",
        "/v1/organize/duplicates?top=0",
        "/v1/organize/tree-cure?min=-1e-50",
        "/v1/organize/tree-cure?min=1.0000000596046447753906251",
        "/v1/organize/tree-cure?top=101",
        "/v1/organize/tree-cure?unknown=1",
    ] {
        assert_eq!(
            request(app, "GET", bad, Some(TOKEN)).await?.status(),
            StatusCode::BAD_REQUEST,
            "{bad}"
        );
    }

    Ok(())
}
