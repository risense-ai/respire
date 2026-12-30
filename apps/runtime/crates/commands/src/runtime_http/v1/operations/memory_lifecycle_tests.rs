//! Assertions for /v1/memories/{memoryId}/{restore,purge,promote} lifecycle endpoints.
use super::*;

pub(super) async fn check(app: &Router, id: &str) -> Result<()> {
    let path = format!("/v1/memories/{id}");
    let store = crate::engine::build_local()?;
    let captured = store.entry_record(id)?.context("lifecycle tombstone")?;
    let mut historical = captured.entry;
    historical.user = "historical-payload-author".into();
    historical.updated_at = store.edit_stamp(id)?;
    store.put_entry(&historical, &captured.memory.user, &historical.updated_at, true,
        Some(captured.version), &[])?;

    // Restore soft-deleted entry, verify GET succeeds, and verify active-entry restore is idempotent.
    let restored = json_response(
        send(app, "POST", &format!("{path}/restore"), Some(TOKEN), None).await?,
        StatusCode::OK,
    )
    .await?;
    assert_eq!(restored, json!({"id": id, "restored": true}));
    let current = store.entry_record(id)?.context("restored lifecycle entry")?;
    assert_eq!(current.memory.user, captured.memory.user);
    assert_eq!(current.entry.user, historical.user);
    assert_eq!(
        request(app, "GET", &path, Some(TOKEN)).await?.status(),
        StatusCode::OK
    );
    let restored_active = json_response(
        send(app, "POST", &format!("{path}/restore"), Some(TOKEN), None).await?,
        StatusCode::OK,
    )
    .await?;
    assert_eq!(restored_active, json!({"id": id, "restored": true}));

    // Promote root -> changed:false; promote grandchild -> moves to root parent.
    let root_promote = json_response(
        send(app, "POST", &format!("{path}/promote"), Some(TOKEN), None).await?,
        StatusCode::OK,
    )
    .await?;
    assert_eq!(root_promote["changed"], json!(false));

    let child = json_response(
        send(
            app,
            "POST",
            "/v1/memories",
            Some(TOKEN),
            Some(json!({"content":"child","parent_id":id})),
        )
        .await?,
        StatusCode::CREATED,
    )
    .await?;
    let grandchild = json_response(
        send(
            app,
            "POST",
            "/v1/memories",
            Some(TOKEN),
            Some(json!({"content":"grandchild","parent_id":child["id"]})),
        )
        .await?,
        StatusCode::CREATED,
    )
    .await?;
    let grandchild_id = grandchild["id"].as_str().context("grandchild id")?;
    let promoted = json_response(
        send(
            app,
            "POST",
            &format!("/v1/memories/{grandchild_id}/promote"),
            Some(TOKEN),
            None,
        )
        .await?,
        StatusCode::OK,
    )
    .await?;
    assert_eq!(
        promoted,
        json!({"id": grandchild_id, "new_parent": id, "changed": true})
    );

    // Soft-deleted child cannot be promoted.
    let child_id = child["id"].as_str().context("child id")?;
    assert_eq!(
        request(app, "DELETE", &format!("/v1/memories/{child_id}"), Some(TOKEN)).await?.status(),
        StatusCode::NO_CONTENT
    );
    let deleted_promote = json_response(
        send(
            app,
            "POST",
            &format!("/v1/memories/{child_id}/promote"),
            Some(TOKEN),
            None,
        )
        .await?,
        StatusCode::OK,
    )
    .await?;
    assert_eq!(
        deleted_promote,
        json!({"id": child_id, "new_parent": "", "changed": false, "reason": "already_root_or_deleted"})
    );

    // Unique prefix and %23-prefixed identifiers must not match or mutate the existing memory.
    let prefix = &id[..id.len().min(8)];
    for bad in [prefix.to_owned(), format!("%23{id}")] {
        assert_eq!(
            send(app, "POST", &format!("/v1/memories/{bad}/purge"), Some(TOKEN), None)
                .await?
                .status(),
            StatusCode::NOT_FOUND
        );
    }
    assert_eq!(
        request(app, "GET", &path, Some(TOKEN)).await?.status(),
        StatusCode::OK
    );

    // Purge removes ciphertext and makes restore return 404 while repeated purge stays idempotent.
    for extra_id in [grandchild_id, child_id, id] {
        let purged = json_response(
            send(
                app,
                "POST",
                &format!("/v1/memories/{extra_id}/purge"),
                Some(TOKEN),
                None,
            )
            .await?,
            StatusCode::OK,
        )
        .await?;
        assert_eq!(purged, json!({"id": extra_id, "purged": true}));
    }
    let purged_again = json_response(
        send(app, "POST", &format!("{path}/purge"), Some(TOKEN), None).await?,
        StatusCode::OK,
    )
    .await?;
    assert_eq!(purged_again, json!({"id": id, "purged": true}));
    assert_eq!(
        send(app, "POST", &format!("{path}/restore"), Some(TOKEN), None)
            .await?
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(
            app,
            "POST",
            "/v1/memories/nonexistent-lifecycle-id/purge",
            Some(TOKEN),
            None,
        )
        .await?
        .status(),
        StatusCode::NOT_FOUND
    );
    Ok(())
}
