//! Assertions for /v1/materials/{book,portrait,tree} endpoints.
use super::*;

pub(super) async fn check(app: &Router, memory_id: &str) -> Result<()> {
    let book = json_response(
        request(
            app,
            "GET",
            &format!("/v1/materials/book?root={memory_id}"),
            Some(TOKEN),
        )
        .await?,
        StatusCode::OK,
    )
    .await?;
    assert_eq!(book["root"]["id"], memory_id);
    assert!(book["chapters"].is_array());
    assert!(book["total_entries"].is_u64());

    let portrait = json_response(
        request(app, "GET", "/v1/materials/portrait?limit=20", Some(TOKEN)).await?,
        StatusCode::OK,
    )
    .await?;
    assert!(portrait["preferences"].is_array());
    assert!(portrait["total_entries"].is_u64());

    let tree = json_response(
        request(
            app,
            "GET",
            &format!("/v1/materials/tree?root={memory_id}"),
            Some(TOKEN),
        )
        .await?,
        StatusCode::OK,
    )
    .await?;
    assert_eq!(tree["node"], memory_id);
    assert!(tree["material"].as_str().unwrap_or_default().contains("# rsrs subtree material"));

    for bad in [
        "/v1/materials/book",
        "/v1/materials/book?root=%20",
        "/v1/materials/portrait?limit=0",
        "/v1/materials/portrait?limit=10001",
        "/v1/materials/tree",
        "/v1/materials/tree?unknown=1",
    ] {
        assert_eq!(
            request(app, "GET", bad, Some(TOKEN)).await?.status(),
            StatusCode::BAD_REQUEST,
            "{bad}"
        );
    }

    assert_eq!(
        request(
            app,
            "GET",
            "/v1/materials/book?root=00000000-0000-0000-0000-000000000000",
            Some(TOKEN),
        )
        .await?
        .status(),
        StatusCode::NOT_FOUND
    );

    Ok(())
}
