//! Assertions for /v1/organize/resort/{preview,apply} endpoints.
use super::*;

pub(super) async fn check(app: &Router) -> Result<()> {
    let parent = json_response(
        send(app, "POST", "/v1/memories", Some(TOKEN), Some(json!({"content":"resort parent"}))).await?,
        StatusCode::CREATED,
    ).await?;
    let child = json_response(
        send(app, "POST", "/v1/memories", Some(TOKEN), Some(json!({"content":"resort child"}))).await?,
        StatusCode::CREATED,
    ).await?;
    let child_id = child["id"].as_str().context("child id")?;
    let parent_id = parent["id"].as_str().context("parent id")?;
    let preview = json_response(
        send(
            app,
            "POST",
            "/v1/organize/resort/preview",
            Some(TOKEN),
            Some(json!({ "ops": [{ "id": child_id, "parent": parent_id }] })),
        )
        .await?,
        StatusCode::OK,
    )
    .await?;
    assert_eq!(preview["moved"], 1);
    assert_eq!(preview["applied"], false);
    assert!(preview.get("counter").is_none());
    assert_eq!(preview["items"][0]["id"], child_id);

    let applied = json_response(
        send(
            app,
            "POST",
            "/v1/organize/resort/apply",
            Some(TOKEN),
            Some(json!({ "ops": [{ "id": child_id, "parent": parent_id }] })),
        )
        .await?,
        StatusCode::OK,
    )
    .await?;
    assert_eq!(applied["moved"], 1);
    assert_eq!(applied["applied"], true);
    assert_eq!(applied["counter"], "reset");

    for (path, payload) in [
        ("/v1/organize/resort/preview", json!({ "ops": [] })),
        (
            "/v1/organize/resort/preview",
            json!({ "ops": [{ "id": "", "parent": parent_id }] }),
        ),
        (
            "/v1/organize/resort/apply",
            json!({ "ops": [{ "id": child_id, "parent": " " }] }),
        ),
    ] {
        assert_eq!(
            send(app, "POST", path, Some(TOKEN), Some(payload))
                .await?
                .status(),
            StatusCode::BAD_REQUEST,
            "{path}"
        );
    }

    assert_eq!(
        send(
            app,
            "POST",
            "/v1/organize/resort/preview",
            Some(TOKEN),
            Some(json!({ "ops": [{ "id": child_id, "parent": child_id }] })),
        )
        .await?
        .status(),
        StatusCode::CONFLICT
    );

    assert_eq!(
        send(
            app,
            "POST",
            "/v1/organize/resort/preview",
            Some(TOKEN),
            Some(json!({ "ops": [{ "id": "00000000-0000-0000-0000-000000000000", "parent": parent_id }] })),
        )
        .await?
        .status(),
        StatusCode::NOT_FOUND
    );

    for id in [child_id, parent_id] {
        assert_eq!(
            request(app, "DELETE", &format!("/v1/memories/{id}"), Some(TOKEN))
                .await?
                .status(),
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            send(
                app,
                "POST",
                &format!("/v1/memories/{id}/purge"),
                Some(TOKEN),
                None,
            )
            .await?
            .status(),
            StatusCode::OK
        );
    }

    Ok(())
}
