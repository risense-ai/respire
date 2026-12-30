use super::*;

pub(super) async fn check_resource_routes(app: &Router) -> Result<()> {
    organize_analysis_tests::check(app).await?;
    space_members_tests::check(app).await?;
    host_config_tests::check(app).await?;
    super::super::model_download::tests::check_routes(app).await?;
    let response = request(app, "GET", "/v1/models/catalog", Some(TOKEN)).await?;
    let catalog = json_response(response, StatusCode::OK).await?;
    assert_eq!(catalog["active_model_id"], "granite-311m-r2");
    assert_eq!(
        request(app, "GET", "/v1/models/active-assets", Some(TOKEN))
            .await?
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );

    let recall = |token, request| send(app, "POST", "/v1/memories/recall", token, Some(request));
    let query = json!({"query":"orchid fixture keyword", "top_k":1});
    assert_eq!(
        recall(None, query.clone()).await?.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        recall(Some(TOKEN), json!({"query":"x","top_k":101}))
            .await?
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        recall(Some(TOKEN), json!({"query":"x","space_id":"other"}))
            .await?
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        json_response(recall(Some(TOKEN), query.clone()).await?, StatusCode::OK).await?["hits"],
        json!([])
    );

    let content = format!("orchid fixture keyword {}", "\u{1f680}".repeat(26_000));
    let response = send(
        app,
        "POST",
        "/v1/memories",
        Some(TOKEN),
        Some(json!({"space_id":"main","title":"original","content":content})),
    )
    .await?;
    let created = json_response(response, StatusCode::CREATED).await?;
    let id = created["id"].as_str().context("memory ID")?;
    let path = format!("/v1/memories/{id}");
    let response = send(
        app,
        "PATCH",
        &path,
        Some(TOKEN),
        Some(json!({"title":"edited","tags":["rest"]})),
    )
    .await?;
    let edited = json_response(response, StatusCode::OK).await?;
    assert_eq!(edited["id"], id);
    assert_eq!(edited["content"], content);
    assert_eq!(edited["title"], "edited");
    assert_eq!(edited["tags"], json!(["rest"]));
    assert!(edited["operation_id"].is_string());
    let mut expected = edited.clone();
    expected
        .as_object_mut()
        .context("edited memory object")?
        .remove("operation_id");
    let stored = json_response(
        request(app, "GET", &path, Some(TOKEN)).await?,
        StatusCode::OK,
    )
    .await?;
    assert_eq!(stored, expected);
    let ranked = json_response(recall(Some(TOKEN), query.clone()).await?, StatusCode::OK).await?;
    assert_eq!(ranked["hits"][0]["memory"], expected);
    assert!(ranked["hits"][0]["score"].is_number());
    materials_tests::check(app, created["id"].as_str().context("created id")?).await?;
    organize_resort_tests::check(app).await?;
    memory_export_tests::check(app).await?;
    memory_share_tests::check(app).await?;
    model_engine_tests::check(app).await?;
    organize_plan_tests::check(app).await?;
    session_import_tests::check(app).await?;
    assert_eq!(
        request(app, "DELETE", &path, Some(TOKEN)).await?.status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        request(app, "GET", &path, Some(TOKEN)).await?.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        json_response(recall(Some(TOKEN), query).await?, StatusCode::OK).await?["hits"],
        json!([])
    );
    memory_lifecycle_tests::check(app, created["id"].as_str().context("created id")?).await?;
    diagnostics_tests::check(app).await?;
    organize_analysis_tests::check(app).await?;
    let add_diary = |content| {
        send(
            app,
            "POST",
            "/v1/diary",
            Some(TOKEN),
            Some(json!({"date":"2026-01-02","content":content})),
        )
    };
    let first = json_response(add_diary("first  \n\n").await?, StatusCode::OK).await?;
    let second = json_response(add_diary("second").await?, StatusCode::OK).await?;
    assert_eq!(first["id"], second["id"]);
    assert_eq!(second["content"], "first  \n\nsecond");
    let listing = request(
        app,
        "GET",
        "/v1/diary?space_id=main&date=2026-01-02",
        Some(TOKEN),
    )
    .await?;
    assert_eq!(
        json_response(listing, StatusCode::OK).await?["entries"],
        json!([second])
    );
    let id = first["id"].as_str().context("daily resource ID")?;
    assert_eq!(request(app,"DELETE",&format!("/v1/memories/{id}"),Some(TOKEN)).await?.status(),StatusCode::NO_CONTENT);
    let store = respire_app::service::open_store()?;
    let tombstone = store.entry_record(id)?.context("retained diary resource")?;
    assert!(tombstone.memory.deleted && tombstone.entry.content.contains("first"));
    let mut future = tombstone.entry;
    future.updated_at = "2099-01-01T00:00:00.000Z".into();
    store.put_entry(&future,&tombstone.memory.user,&future.updated_at,true,
        Some(tombstone.version),&tombstone.memory.local_artifact)?;
    let recreated = json_response(add_diary("new segment").await?,StatusCode::OK).await?;
    assert_eq!(recreated["id"],id);
    assert_eq!(recreated["content"],"new segment");
    let current = store.entry_record(id)?.context("recreated diary resource")?;
    assert!(respire_app::transport::compare_timestamps(&current.entry.updated_at,&future.updated_at)?.is_gt());
    assert_eq!(current.version,tombstone.version+2);
    let appended = json_response(add_diary("continued").await?,StatusCode::OK).await?;
    assert_eq!(appended["content"],"new segment\ncontinued");
    Ok(())
}
