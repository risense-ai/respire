//! Integration tests for #307: single-transaction trivial diary aggregation, HTTP recall howto routing, and hooks.
use super::*;

pub(super) const TEST: &str =
    "runtime_http::v1::operations::tests::memory_diary_parity_tests::diary_and_recall_parity_on_production_router";

#[test]
fn diary_and_recall_parity_on_production_router() -> Result<()> {
    production_router_fixture(TEST)
}

pub(super) fn seed(store: &respire_app::transport::local::LocalStore, _urk: [u8; 32]) -> Result<()> {
    store.meta_set("memory_metadata_v1_enabled", "1")?;
    Ok(())
}

pub(super) async fn check(app: &Router) -> Result<()> {
    // 1. Two untitled trivial writes aggregate into one daily track.
    let first = json_response(
        send(
            app,
            "POST",
            "/v1/memories",
            Some(TOKEN),
            Some(json!({
                "content": "checked build logs",
                "space_id": "outline-fixture",
                "importance": "trivial",
                "operation_id": "op-diary-1"
            })),
        )
        .await?,
        StatusCode::CREATED,
    )
    .await?;
    let track_id = first["id"].as_str().context("first id")?.to_owned();

    let second = json_response(
        send(
            app,
            "POST",
            "/v1/memories",
            Some(TOKEN),
            Some(json!({
                "content": "updated release checklist",
                "space_id": "outline-fixture",
                "importance": "trivial",
                "operation_id": "op-diary-2"
            })),
        )
        .await?,
        StatusCode::CREATED,
    )
    .await?;
    assert_eq!(second["id"].as_str(), Some(track_id.as_str()));
    let second_content = second["content"].as_str().context("second content")?;
    assert!(second_content.contains("checked build logs"));
    assert!(second_content.contains("updated release checklist"));

    // 2. Lost-response replay with the same operation_id returns the exact saved item without re-appending.
    let replay = json_response(
        send(
            app,
            "POST",
            "/v1/memories",
            Some(TOKEN),
            Some(json!({
                "content": "updated release checklist",
                "space_id": "outline-fixture",
                "importance": "trivial",
                "operation_id": "op-diary-2"
            })),
        )
        .await?,
        StatusCode::CREATED,
    )
    .await?;
    assert_eq!(replay["content"], second["content"]);

    assert_eq!(request(app, "DELETE", &format!("/v1/memories/{track_id}"), Some(TOKEN)).await?.status(), StatusCode::NO_CONTENT);
    let replacement = json!({"content":"new diary after deletion", "space_id":"outline-fixture",
        "importance":"trivial", "operation_id":"op-diary-after-delete"});
    let renewed = json_response(send(app,"POST","/v1/memories",Some(TOKEN),Some(replacement.clone())).await?,StatusCode::CREATED).await?;
    assert_eq!(renewed["id"], first["id"]);
    let content = renewed["content"].as_str().context("renewed diary content")?;
    assert!(content.contains("new diary after deletion"));
    assert!(!content.contains("checked build logs") && !content.contains("updated release checklist"));
    let renewed_replay = json_response(send(app,"POST","/v1/memories",Some(TOKEN),Some(replacement)).await?,StatusCode::CREATED).await?;
    assert_eq!(renewed_replay["content"],renewed["content"]);

    // 3. Exemptions: explicit title, metadata_patch (summary), Hypothesis kind, and verbose diary_mode stay independent.
    let explicit = json_response(
        send(
            app,
            "POST",
            "/v1/memories",
            Some(TOKEN),
            Some(json!({
                "title": "Standalone Note",
                "content": "explicit title stays separate",
                "space_id": "outline-fixture",
                "importance": "trivial"
            })),
        )
        .await?,
        StatusCode::CREATED,
    )
    .await?;
    assert_ne!(explicit["id"].as_str(), Some(track_id.as_str()));
    assert_eq!(explicit["content"].as_str(), Some("explicit title stays separate"));

    let with_summary = json_response(
        send(
            app,
            "POST",
            "/v1/memories",
            Some(TOKEN),
            Some(json!({
                "content": "metadata patch exempts trivial diary aggregation",
                "space_id": "outline-fixture",
                "importance": "trivial",
                "summary": "exempt summary"
            })),
        )
        .await?,
        StatusCode::CREATED,
    )
    .await?;
    assert_ne!(with_summary["id"].as_str(), Some(track_id.as_str()));

    let hypothesis = json_response(
        send(
            app,
            "POST",
            "/v1/memories",
            Some(TOKEN),
            Some(json!({
                "content": "hypothesis kind exempts trivial diary aggregation",
                "space_id": "outline-fixture",
                "category": "hypothesis",
                "importance": "trivial"
            })),
        )
        .await?,
        StatusCode::CREATED,
    )
    .await?;
    assert_ne!(hypothesis["id"].as_str(), Some(track_id.as_str()));

    let agent_json = respire_app::service::data_dir().join("agent.json");
    let prev_agent_json = std::fs::read(&agent_json).ok();
    std::fs::write(&agent_json, br#"{"diary_mode":"verbose"}"#)?;
    let verbose = json_response(
        send(
            app,
            "POST",
            "/v1/memories",
            Some(TOKEN),
            Some(json!({
                "content": "verbose mode exempts trivial diary aggregation",
                "space_id": "outline-fixture",
                "importance": "trivial"
            })),
        )
        .await?,
        StatusCode::CREATED,
    )
    .await?;
    if let Some(prev) = prev_agent_json {
        std::fs::write(&agent_json, prev)?;
    } else {
        let _ = std::fs::remove_file(&agent_json);
    }
    assert_ne!(verbose["id"].as_str(), Some(track_id.as_str()));

    // 4. Verify real PostRemember HTTP hook event was returned on POST /v1/memories response.
    let remember_events = first["host_plugin_events"]
        .as_array()
        .context("first host_plugin_events")?;
    assert!(
        remember_events.iter().any(|ev| {
            ev["event"] == "post-remember" && ev["data"]["id"] == track_id.as_str()
        }),
        "expected real PostRemember HTTP event for track {track_id}, got {remember_events:?}"
    );

    // 5. HTTP recall routes how-to query through recall_with_mode on a device-local space and recovers Kind::Skill.
    let space = json_response(
        send(
            app,
            "POST",
            "/v1/spaces",
            Some(TOKEN),
            Some(json!({"name": "diary-recall-parity"})),
        )
        .await?,
        StatusCode::CREATED,
    )
    .await?;
    let parity_space_id = space["id"].as_str().context("parity space id")?;
    for idx in 0..4 {
        json_response(
            send(
                app,
                "POST",
                "/v1/memories",
                Some(TOKEN),
                Some(json!({
                    "space_id": parity_space_id,
                    "title": format!("How to deploy respire service note {idx}"),
                    "content": format!("how to deploy respire service fact {idx}"),
                    "category": "context",
                    "importance": "important"
                })),
            )
            .await?,
            StatusCode::CREATED,
        )
        .await?;
    }
    let created_skill = json_response(
        send(
            app,
            "POST",
            "/v1/memories",
            Some(TOKEN),
            Some(json!({
                "space_id": parity_space_id,
                "title": "Service Rollout Runbook",
                "content": "## When\nReleasing\n## Steps\n1. Run rsrs serve\n## Pitfalls\nCheck ports\n## Verify\nGET /health",
                "category": "skill",
                "importance": "important"
            })),
        )
        .await?,
        StatusCode::CREATED,
    )
    .await?;
    let skill_id = created_skill["id"].as_str().context("skill id")?;

    let recalled = json_response(
        send(
            app,
            "POST",
            "/v1/memories/recall",
            Some(TOKEN),
            Some(json!({
                "query": "how to deploy respire service",
                "space_id": parity_space_id,
                "top_k": 4
            })),
        )
        .await?,
        StatusCode::OK,
    )
    .await?;
    let hits = recalled["hits"].as_array().context("hits array")?;
    assert!(
        hits.iter().take(3).any(|h| h["memory"]["id"] == skill_id),
        "expected howto routing to promote skill {skill_id} into top 3, got {hits:?}"
    );
    let recall_events = recalled["host_plugin_events"]
        .as_array()
        .context("recalled host_plugin_events")?;
    assert!(
        recall_events.iter().any(|ev| {
            ev["event"] == "post-recall" && ev["data"]["query"] == "how to deploy respire service"
        }),
        "expected real PostRecall HTTP event, got {recall_events:?}"
    );
    Ok(())
}
