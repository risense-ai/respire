//! Comprehensive #309 regression suite: 2x2 compatibility, exemptions, threshold boundaries, diary, and concurrency.
use super::*;

pub(super) const TEST: &str =
    "runtime_http::v1::operations::tests::memory_governance_regression_tests::governance_regression_matrix_on_production_router";

#[test]
fn governance_regression_matrix_on_production_router() -> Result<()> {
    production_router_fixture(TEST)
}

fn fixture_hash_transport(
    request: &Value,
    _selection: &respire_app::core_sdk::profiles::Selection,
) -> Result<Value> {
    let text = request["input"]
        .as_array()
        .and_then(|rows| rows.first())
        .and_then(Value::as_str)
        .unwrap_or_default();
    let mut vec = vec![0.0_f32; 8];
    if text.contains("threshold-merge-050") {
        vec[0] = 1.0;
    } else if text.contains("threshold-below-025") {
        vec[0] = 0.10;
        vec[1] = 0.994_987_4;
    } else if text.contains("completely-disjoint-orthogonal-entry") {
        vec[3] = 1.0;
    } else if text.contains("zxq-concurrent-empty-cand") {
        // Orthogonal cosine axis. The concurrency query shares no tokens with
        // the seeded library rows (rank.rs tokenize keeps ASCII terms of
        // length >= 2), so its candidate set stays empty under the no-gate
        // fusion path; the 201/409 race assertion below relies on that.
        vec[6] = 1.0;
    } else if text.contains("zxq-stale-empty-cand") {
        // Orthogonal cosine axis. The stale query still shares the zxq/empty/cand
        // tokens with the winner content above (rank.rs tokenize keeps ASCII
        // terms of length >= 2), so BM25 may match; the 409 candidate_set_stale
        // assertion below does not depend on an empty candidate set.
        vec[7] = 1.0;
    } else if text.contains("gov-needle") {
        vec[0] = 1.0;
    } else {
        vec[2] = 1.0;
    }
    Ok(json!({ "data": [{ "index": 0, "embedding": vec }] }))
}

fn fixture_selection() -> Result<respire_app::core_sdk::profiles::Selection> {
    use respire_app::core_sdk::{
        onnx::Engine,
        profiles::{generation_key_for_profile, BackendProfile, ModelProfile, Selection},
    };
    let mut selection = Selection {
        model: "fixture-gov-reg-embed".into(),
        backend: "fixture-host-transport".into(),
        engine: Engine::Cpu,
        variant: None,
        profile: ModelProfile {
            id: "fixture-gov-reg-embed".into(),
            embedding: json!({
                "model_id": "fixture-gov-reg-embed",
                "revision": "rev-1",
                "dimensions": 8,
                "max_tokens": 512,
                "pooling": "mean",
                "normalize": true,
                "query_prefix": "",
                "document_prefix": ""
            }),
            onnx: Value::Null,
            weights: None,
            tokenizer: None,
            companions: Vec::new(),
            isolate_engines: false,
        },
        backend_profile: BackendProfile {
            id: "fixture-host-transport".into(),
            backend: "host_transport".into(),
            native: None,
            provider: Some("fixture".into()),
            protocol: Some("openai_embeddings".into()),
            endpoint: None,
            keyring_service: None,
            keyring_account: None,
        },
        generation: String::new(),
    };
    selection.generation = generation_key_for_profile(&selection)?;
    Ok(selection)
}

pub(super) fn seed(store: &respire_app::transport::local::LocalStore, urk: [u8; 32]) -> Result<()> {
    use respire_app::{
        core_sdk::profiles, memory::bge::BgeEmbedder, MemoryEngine, MemoryTransport, SessionKeys,
    };
    profiles::set_transport(fixture_hash_transport)?;
    let selection = fixture_selection()?;
    let rev = store.memory_revision()?;
    store.activate_selection(&selection, &rev)?;
    profiles::set_active(Some(selection.clone()));
    let keys = SessionKeys::from_urk(urk)?;
    let embedder = BgeEmbedder::load_model(&selection.model)?;

    for (id, title, content) in [
        ("gov-cand-merge", "Merge 050", "gov-needle threshold-merge-050 candidate"),
        ("gov-cand-merge-2", "Merge 050 Two", "gov-needle threshold-merge-050 second candidate"),
        ("gov-cand-below", "Below 025", "threshold-below-025 candidate"),
        ("gov-legacy-src", "Legacy Merge Src", "legacy merge source entry"),
        ("gov-new-src", "Governed Merge Src", "governed merge source entry"),
    ] {
        let mut entry = crate::runtime_http::v1::writes::new_entry(
            "sse-fixture".into(),
            title.into(),
            content.into(),
        );
        entry.id = id.into();
        entry.importance = "important".into();
        assert!(store.put(&MemoryEngine::seal(&keys, &embedder, &entry, "sse-fixture")?)?);
    }
    Ok(())
}

async fn send_gated(app: &Router, method: &str, uri: &str, body: Option<Value>) -> Result<Response> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::HOST, BOUND.to_string())
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header("x-respire-dedup-gate", "1")
        .extension(ConnectInfo(crate::network::Peer(BOUND)));
    let bytes = if let Some(body) = body {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
        serde_json::to_vec(&body)?
    } else {
        Vec::new()
    };
    Ok(app.clone().oneshot(builder.body(Body::from(bytes))?).await?)
}

pub(super) async fn check(app: &Router) -> Result<()> {
    // 1. Threshold boundaries (0.25 excluded, 0.35 -> parent, 0.50 -> merge).
    let cands = json_response(
        send(
            app,
            "POST",
            "/v1/memories/candidates",
            Some(TOKEN),
            Some(json!({ "content": "gov-needle", "space_id": "outline-fixture" })),
        )
        .await?,
        StatusCode::OK,
    )
    .await?;
    let merge_ids: Vec<&str> = cands["merge"]
        .as_array()
        .context("merge array")?
        .iter()
        .filter_map(|v| v["entry"]["id"].as_str())
        .collect();
    let parent_ids: Vec<&str> = cands["parent"]
        .as_array()
        .context("parent array")?
        .iter()
        .filter_map(|v| v["entry"]["id"].as_str())
        .collect();
    assert!(merge_ids.contains(&"gov-cand-merge"), "expected merge in {cands}");
    assert!(merge_ids.contains(&"gov-cand-merge-2"), "expected second merge in {cands}");
    assert!(!merge_ids.contains(&"gov-cand-below"), "0.10 must not be in merge");
    assert!(!parent_ids.contains(&"gov-cand-below"), "0.10 must not be in parent");

    // 1b. Truncated candidate page (limit=1 across >=2 candidates) omits review_token and provides next_cursor.
    let trunc_cands = json_response(
        send(
            app,
            "POST",
            "/v1/memories/candidates",
            Some(TOKEN),
            Some(json!({ "content": "gov-needle", "space_id": "outline-fixture", "limit": 1 })),
        )
        .await?,
        StatusCode::OK,
    )
    .await?;
    assert_eq!(trunc_cands["truncated"], true);
    assert!(trunc_cands["review_token"].is_null());
    assert!(trunc_cands["next_cursor"].is_string());

    // 2. Governed trivial with extended kind (hypothesis) does NOT bypass dedup gate -> 422
    //    (run before any seal_for_indexing write puts the store into IndexPending).
    let hyp_resp = send_gated(
        app,
        "POST",
        "/v1/memories",
        Some(json!({
            "content": "gov-needle",
            "space_id": "outline-fixture",
            "importance": "trivial",
            "category": "hypothesis"
        })),
    )
    .await?;
    let hyp_status = hyp_resp.status();
    let hyp_body = to_bytes(hyp_resp.into_body(), usize::MAX).await?;
    assert_eq!(
        hyp_status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "unexpected status {hyp_status}: {}",
        String::from_utf8_lossy(&hyp_body)
    );

    // 3. Empty-candidate snapshot staleness (deterministic 409 candidate_set_stale + non-persistence)
    //    and concurrent empty-candidate insertion interleaving (while indexed):
    let empty_cands = json_response(
        send(
            app,
            "POST",
            "/v1/memories/candidates",
            Some(TOKEN),
            Some(json!({
                "content": "zxq-stale-empty-cand-4b8e2d1a-7f3c-4a96-b1d5-6e0f8c2a9b47",
                "space_id": "outline-fixture"
            })),
        )
        .await?,
        StatusCode::OK,
    )
    .await?;
    let empty_token = empty_cands["review_token"]
        .as_str()
        .context("empty candidates review_token")?
        .to_owned();

    let (r1, r2) = tokio::join!(
        send_gated(
            app,
            "POST",
            "/v1/memories",
            Some(json!({
                "content": "zxq-concurrent-empty-cand-9f3a7b2e-4c1d-4e8a-b5f6-0d2e7a9c3b14",
                "space_id": "outline-fixture",
                "importance": "important",
                "allow_root": true,
                "operation_id": "op-gov-replay-1"
            })),
        ),
        send_gated(
            app,
            "POST",
            "/v1/memories",
            Some(json!({
                "content": "zxq-concurrent-empty-cand-9f3a7b2e-4c1d-4e8a-b5f6-0d2e7a9c3b14",
                "space_id": "outline-fixture",
                "importance": "important",
                "allow_root": true,
                "operation_id": "op-gov-replay-2"
            })),
        )
    );
    let r1 = r1?;
    let r2 = r2?;
    let s1 = r1.status();
    let s2 = r2.status();
    let b1 = to_bytes(r1.into_body(), usize::MAX).await?;
    let b2 = to_bytes(r2.into_body(), usize::MAX).await?;
    assert!(
        (s1 == StatusCode::CREATED && matches!(s2, StatusCode::CONFLICT | StatusCode::SERVICE_UNAVAILABLE))
            || (s2 == StatusCode::CREATED && matches!(s1, StatusCode::CONFLICT | StatusCode::SERVICE_UNAVAILABLE)),
        "expected one 201 and one 409/503, got ({s1}, {s2})"
    );
    let (winner_op, winner_body) = if s1 == StatusCode::CREATED {
        ("op-gov-replay-1", b1)
    } else {
        ("op-gov-replay-2", b2)
    };
    let winner_json: Value = serde_json::from_slice(&winner_body)?;
    let empty_created_id = winner_json["id"].as_str().context("winner id")?.to_owned();

    // Now submit the zxq stale token with the pre-commit empty-candidate review_token:
    // commit-time snapshot validation must reject with 409 candidate_set_stale and not persist it.
    let stale_empty_resp = send_gated(
        app,
        "POST",
        "/v1/memories",
        Some(json!({
            "content": "zxq-stale-empty-cand-4b8e2d1a-7f3c-4a96-b1d5-6e0f8c2a9b47",
            "space_id": "outline-fixture",
            "importance": "important",
            "allow_root": true,
            "review_token": empty_token
        })),
    )
    .await?;
    assert_eq!(stale_empty_resp.status(), StatusCode::CONFLICT);
    let stale_empty_err: Value =
        serde_json::from_slice(&to_bytes(stale_empty_resp.into_body(), usize::MAX).await?)?;
    assert_eq!(stale_empty_err["code"], "candidate_set_stale");
    let list_after_stale = json_response(
        request(app, "GET", "/v1/memories?space_id=outline-fixture&limit=50", Some(TOKEN)).await?,
        StatusCode::OK,
    )
    .await?;
    let items_after = list_after_stale["items"].as_array().context("items array")?;
    assert_eq!(
        items_after
            .iter()
            .filter(|it| it["content"]
                == "zxq-concurrent-empty-cand-9f3a7b2e-4c1d-4e8a-b5f6-0d2e7a9c3b14")
            .count(),
        1,
        "concurrent empty-candidate race must persist at most once"
    );
    assert!(
        !items_after.iter().any(|it| it["content"] == "zxq-stale-empty-cand-4b8e2d1a-7f3c-4a96-b1d5-6e0f8c2a9b47"),
        "stale empty-candidate write must not persist"
    );

    // 4. Exemptions & 2x2 Compatibility (ordinary trivial, supersedes/see_also, legacy create/patch/merge).
    json_response(
        send_gated(
            app,
            "POST",
            "/v1/memories",
            Some(json!({
                "content": "gov-needle trivial diary note",
                "space_id": "outline-fixture",
                "importance": "trivial"
            })),
        )
        .await?,
        StatusCode::CREATED,
    )
    .await?;
    json_response(
        send_gated(
            app,
            "POST",
            "/v1/memories",
            Some(json!({
                "title": "Standalone Diary",
                "content": "gov-needle titled trivial note",
                "space_id": "outline-fixture",
                "importance": "trivial"
            })),
        )
        .await?,
        StatusCode::CREATED,
    )
    .await?;
    let sup_missing_parent = send_gated(
        app,
        "POST",
        "/v1/memories",
        Some(json!({
            "content": "gov-needle",
            "space_id": "outline-fixture",
            "importance": "important",
            "supersedes": "gov-cand-merge"
        })),
    )
    .await?;
    assert_eq!(sup_missing_parent.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let sup_err: Value =
        serde_json::from_slice(&to_bytes(sup_missing_parent.into_body(), usize::MAX).await?)?;
    assert_eq!(sup_err["code"], "parent_required");
    json_response(
        send_gated(
            app,
            "POST",
            "/v1/memories",
            Some(json!({
                "content": "gov-needle",
                "space_id": "outline-fixture",
                "importance": "important",
                "supersedes": "gov-cand-merge",
                "allow_root": true
            })),
        )
        .await?,
        StatusCode::CREATED,
    )
    .await?;
    json_response(
        send_gated(
            app,
            "POST",
            "/v1/memories",
            Some(json!({
                "content": "gov-needle",
                "space_id": "outline-fixture",
                "importance": "important",
                "see_also": ["gov-cand-merge"],
                "allow_root": true
            })),
        )
        .await?,
        StatusCode::CREATED,
    )
    .await?;
    let legacy_created = json_response(
        send(
            app,
            "POST",
            "/v1/memories",
            Some(TOKEN),
            Some(json!({
                "content": "gov-needle legacy create",
                "space_id": "outline-fixture",
                "importance": "important"
            })),
        )
        .await?,
        StatusCode::CREATED,
    )
    .await?;
    let legacy_id = legacy_created["id"].as_str().context("legacy id")?;
    json_response(
        send(
            app,
            "PATCH",
            &format!("/v1/memories/{legacy_id}"),
            Some(TOKEN),
            Some(json!({ "content": "gov-needle legacy patched" })),
        )
        .await?,
        StatusCode::OK,
    )
    .await?;

    // 5. Legacy merge without source_revisions succeeds (201); governed merge with valid evidence.record_revision succeeds (201);
    //    subsequent governed create fails closed (503) while merge replacement is IndexPending.
    json_response(
        send(
            app,
            "POST",
            "/v1/memories/merge",
            Some(TOKEN),
            Some(json!({
                "ids": ["gov-legacy-src"],
                "content": "merged legacy content",
                "space_id": "outline-fixture"
            })),
        )
        .await?,
        StatusCode::CREATED,
    )
    .await?;
    let gov_src = json_response(
        request(app, "GET", "/v1/memories/gov-new-src", Some(TOKEN)).await?,
        StatusCode::OK,
    )
    .await?;
    let gov_src_rev = gov_src["evidence"]["record_revision"]
        .as_str()
        .context("gov-new-src record_revision")?;
    json_response(
        send_gated(
            app,
            "POST",
            "/v1/memories/merge",
            Some(json!({
                "ids": ["gov-new-src"],
                "content": "governed merged content",
                "space_id": "outline-fixture",
                "source_revisions": { "gov-new-src": gov_src_rev }
            })),
        )
        .await?,
        StatusCode::CREATED,
    )
    .await?;
    // Replay-first succeeds even while IndexPending; fresh governed write fails closed with 503 index_pending.
    let replayed = json_response(
        send_gated(
            app,
            "POST",
            "/v1/memories",
            Some(json!({
                "content": "zxq-concurrent-empty-cand-9f3a7b2e-4c1d-4e8a-b5f6-0d2e7a9c3b14",
                "space_id": "outline-fixture",
                "importance": "important",
                "allow_root": true,
                "operation_id": winner_op
            })),
        )
        .await?,
        StatusCode::CREATED,
    )
    .await?;
    assert_eq!(replayed["id"], empty_created_id);

    let idx_pending = send_gated(
        app,
        "POST",
        "/v1/memories",
        Some(json!({
            "content": "gov-needle after merge",
            "space_id": "outline-fixture",
            "importance": "important"
        })),
    )
    .await?;
    assert_eq!(idx_pending.status(), StatusCode::SERVICE_UNAVAILABLE);
    let idx_err: Value =
        serde_json::from_slice(&to_bytes(idx_pending.into_body(), usize::MAX).await?)?;
    assert_eq!(idx_err["code"], "index_pending");
    assert_eq!(idx_err["retryable"], true);

    Ok(())
}
