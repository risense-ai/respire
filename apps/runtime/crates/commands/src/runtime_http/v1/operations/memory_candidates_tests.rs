//! Integration tests for POST /v1/memories/candidates classification, pagination, and cursor staleness.
use super::*;
use crate::runtime_http::v1::writes;

pub(super) const TEST: &str =
    "runtime_http::v1::operations::tests::memory_candidates_tests::candidates_pagination_and_staleness_on_production_router";

#[test]
fn candidates_pagination_and_staleness_on_production_router() -> Result<()> {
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
    if text.contains("unified candidate pagination needle") {
        // respire 2.0 fuses the semantic channel with a full-pool min-max
        // stretch, so a constant cosine channel maps to all zeros (rerank.rs
        // `pool_cos_bounds`). A single shared embedding for every candidate
        // would therefore score 0 and admit none, breaking the pagination
        // contract. Give each candidate a distinct cosine so the pool has a
        // real span and every candidate qualifies.
        let index = text
            .rsplit(" item ")
            .next()
            .and_then(|suffix| suffix.trim().parse::<f32>().ok())
            .unwrap_or(0.0);
        // The lower bound must clear sim_min after min-max fusion so all
        // twenty-five candidates qualify; a 0.30 floor leaves the lowest row
        // just under the gate and the page reports 24 instead of 25.
        vec[0] = 0.45 + (index / 24.0) * 0.55;
        vec[1] = (1.0 - vec[0] * vec[0]).max(0.0).sqrt();
    } else if text.contains("zxq-anchor-lowcos") {
        // Anchor row on an orthogonal axis: cosine 0.0 becomes the pool
        // minimum under min-max fusion, so its stretch collapses to 0 and
        // the score floor excludes it while the twenty-five real candidates
        // keep a positive stretch and qualify.
        vec[6] = 1.0;
    } else {
        vec[1] = 1.0;
    }
    Ok(json!({ "data": [{ "index": 0, "embedding": vec }] }))
}

fn fixture_selection() -> Result<respire_app::core_sdk::profiles::Selection> {
    use respire_app::core_sdk::{
        onnx::Engine,
        profiles::{generation_key_for_profile, BackendProfile, ModelProfile, Selection},
    };
    let mut selection = Selection {
        model: "fixture-candidates-embed".into(),
        backend: "fixture-host-transport".into(),
        engine: Engine::Cpu,
        variant: None,
        profile: ModelProfile {
            id: "fixture-candidates-embed".into(),
            embedding: json!({
                "model_id": "fixture-candidates-embed",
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
    let needle = "unified candidate pagination needle";
    for index in 0..25 {
        let mut entry = writes::new_entry(
            "sse-fixture".into(),
            format!("Candidate {index:02}"),
            format!("{needle} item {index:02}"),
        );
        entry.id = format!("cand-{index:02}");
        entry.importance = "important".into();
        assert!(store.put(&MemoryEngine::seal(&keys, &embedder, &entry, "sse-fixture")?)?);
    }
    // Anchor row with zero lexical overlap and an orthogonal cosine: it
    // pins the pool minimum to 0.0 so the twenty-five real candidates all
    // keep a positive min-max stretch and qualify.
    let mut anchor = writes::new_entry(
        "sse-fixture".into(),
        "zxq anchor lowcos".into(),
        "zxq-anchor-lowcos orthogonal anchor".into(),
    );
    anchor.id = "cand-anchor".into();
    anchor.importance = "important".into();
    assert!(store.put(&MemoryEngine::seal(
        &keys,
        &embedder,
        &anchor,
        "sse-fixture"
    )?)?);
    // Trivial entry matching the exact needle must be excluded from candidate classification.
    let mut trivial = writes::new_entry(
        "sse-fixture".into(),
        "Trivial candidate".into(),
        format!("{needle} trivial"),
    );
    trivial.id = "cand-trivial".into();
    trivial.importance = "trivial".into();
    assert!(store.put(&MemoryEngine::seal(&keys, &embedder, &trivial, "sse-fixture")?)?);
    Ok(())
}

pub(super) async fn check(app: &Router) -> Result<()> {
    let query_content = "unified candidate pagination needle";
    let page1 = json_response(
        send(
            app,
            "POST",
            "/v1/memories/candidates",
            Some(TOKEN),
            Some(json!({"content": query_content, "space_id": "outline-fixture"})),
        )
        .await?,
        StatusCode::OK,
    )
    .await?;

    assert_eq!(page1["limit"], 20);
    assert_eq!(page1["truncated"], true);
    assert_eq!(page1["total_candidates"], 25);
    assert!(page1["retrieval_revision"].as_i64().is_some());
    let cursor1 = page1["next_cursor"].as_str().context("expected next_cursor")?.to_owned();

    let page1_ids: Vec<String> = page1["merge"]
        .as_array()
        .context("merge array")?
        .iter()
        .chain(page1["parent"].as_array().context("parent array")?.iter())
        .map(|item| item["entry"]["id"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(page1_ids.len(), 20);
    assert!(!page1_ids.iter().any(|id| id == "cand-trivial"));

    // Invalid limit and malformed cursor return 400.
    assert_eq!(
        send(
            app,
            "POST",
            "/v1/memories/candidates",
            Some(TOKEN),
            Some(json!({"content": query_content, "space_id": "outline-fixture", "limit": 0})),
        )
        .await?
        .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        send(
            app,
            "POST",
            "/v1/memories/candidates",
            Some(TOKEN),
            Some(json!({"content": query_content, "space_id": "outline-fixture", "limit": 101})),
        )
        .await?
        .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        send(
            app,
            "POST",
            "/v1/memories/candidates",
            Some(TOKEN),
            Some(json!({"content": query_content, "space_id": "outline-fixture", "cursor": "not-valid-b64"})),
        )
        .await?
        .status(),
        StatusCode::BAD_REQUEST
    );
    // Reusing cursor with different content returns 400.
    assert_eq!(
        send(
            app,
            "POST",
            "/v1/memories/candidates",
            Some(TOKEN),
            Some(json!({"content": "completely different query", "space_id": "outline-fixture", "cursor": cursor1.clone()})),
        )
        .await?
        .status(),
        StatusCode::BAD_REQUEST
    );

    // Verify cursor carries library_key and valid RFC3339 scoring_now, and rejects unsigned/tampered cursors.
    {
        use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
        let (payload_b64, sig_b64) = cursor1.split_once('.').context("signed cursor")?;
        let raw_bytes = URL_SAFE_NO_PAD.decode(payload_b64)?;
        let mut cursor_json: Value = serde_json::from_slice(&raw_bytes)?;
        assert!(cursor_json["library_key"].as_str().is_some_and(|v| !v.is_empty()));
        let scoring_now = cursor_json["scoring_now"].as_str().context("scoring_now")?;
        chrono::DateTime::parse_from_rfc3339(scoring_now)?;

        // Valid RFC3339 scoring_now tampering with original signature must return 400.
        cursor_json["scoring_now"] = json!("2020-01-01T00:00:00Z");
        let tampered_rfc3339_payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&cursor_json)?);
        let tampered_rfc3339 = format!("{tampered_rfc3339_payload}.{sig_b64}");

        // Invalid timestamp tampering with original signature must return 400.
        cursor_json["scoring_now"] = json!("not-a-timestamp");
        let tampered_bad_ts_payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&cursor_json)?);
        let tampered_bad_ts = format!("{tampered_bad_ts_payload}.{sig_b64}");

        // Corrupted signature on valid payload must return 400.
        let mut bad_sig_bytes = URL_SAFE_NO_PAD.decode(sig_b64)?;
        bad_sig_bytes[0] ^= 0xff;
        let bad_sig_cursor = format!("{payload_b64}.{}", URL_SAFE_NO_PAD.encode(bad_sig_bytes));

        for bad_cursor in [
            tampered_rfc3339,
            tampered_bad_ts,
            payload_b64.to_owned(),
            bad_sig_cursor,
        ] {
            assert_eq!(
                send(
                    app,
                    "POST",
                    "/v1/memories/candidates",
                    Some(TOKEN),
                    Some(json!({"content": query_content, "space_id": "outline-fixture", "cursor": bad_cursor})),
                )
                .await?
                .status(),
                StatusCode::BAD_REQUEST
            );
        }
    }

    // Cross-library reuse of cursor1 (even in another local space in the same profile) returns 400.
    let other_space = json_response(
        send(
            app,
            "POST",
            "/v1/spaces",
            Some(TOKEN),
            Some(json!({"name": "cursor-isolation"})),
        )
        .await?,
        StatusCode::CREATED,
    )
    .await?;
    let other_space_id = other_space["id"].as_str().context("other space id")?;
    assert_eq!(
        send(
            app,
            "POST",
            "/v1/memories/candidates",
            Some(TOKEN),
            Some(json!({"content": query_content, "space_id": other_space_id, "cursor": cursor1.clone()})),
        )
        .await?
        .status(),
        StatusCode::BAD_REQUEST
    );

    // R9: In a device-local space, creating an unindexed trivial memory must NOT block
    // subsequent governed important creation with HTTP 503.
    json_response(
        send(
            app,
            "POST",
            "/v1/memories",
            Some(TOKEN),
            Some(json!({"content": "local diary note", "space_id": other_space_id, "importance": "trivial"})),
        )
        .await?,
        StatusCode::CREATED,
    )
    .await?;
    let mut local_important = Request::post("/v1/memories")
        .header(header::HOST, BOUND.to_string())
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header("X-Respire-Dedup-Gate", "1")
        .body(Body::from(serde_json::to_vec(&json!({
            "content": "important local rule",
            "space_id": other_space_id,
            "importance": "important"
        }))?))?;
    local_important
        .extensions_mut()
        .insert(ConnectInfo(crate::network::Peer(BOUND)));
    let local_important_resp = tokio::time::timeout(WAIT, app.clone().oneshot(local_important)).await??;
    assert_eq!(local_important_resp.status(), StatusCode::CREATED);

    // Fetch second page using cursor.
    let page2 = json_response(
        send(
            app,
            "POST",
            "/v1/memories/candidates",
            Some(TOKEN),
            Some(json!({"content": query_content, "space_id": "outline-fixture", "cursor": cursor1.clone()})),
        )
        .await?,
        StatusCode::OK,
    )
    .await?;
    assert_eq!(page2["limit"], 20);
    assert_eq!(page2["truncated"], false);
    assert_eq!(page2["total_candidates"], 25);
    assert_eq!(page2["next_cursor"], Value::Null);
    let page2_ids: Vec<String> = page2["merge"]
        .as_array()
        .context("merge array page 2")?
        .iter()
        .chain(page2["parent"].as_array().context("parent array page 2")?.iter())
        .map(|item| item["entry"]["id"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(page2_ids.len(), 5);

    let mut all_ids = page1_ids;
    all_ids.extend(page2_ids);
    all_ids.sort();
    all_ids.dedup();
    assert_eq!(all_ids.len(), 25);

    // Changing query_settings via core_config invalidates cursor1 with 409 candidate_set_stale.
    let cfg_rev = respire_app::core_config::revision()?;
    let applied = respire_app::core_config::apply(
        respire_protocol::core_config::CoreConfigCandidate {
            read_heat: json!(true),
            recall_fusion: Value::Null,
        },
        cfg_rev,
    )?;
    let cfg_stale = json_response(
        send(
            app,
            "POST",
            "/v1/memories/candidates",
            Some(TOKEN),
            Some(json!({"content": query_content, "space_id": "outline-fixture", "cursor": cursor1.clone()})),
        )
        .await?,
        StatusCode::CONFLICT,
    )
    .await?;
    assert_eq!(cfg_stale["code"], "candidate_set_stale");
    respire_app::core_config::apply(
        respire_protocol::core_config::CoreConfigCandidate {
            read_heat: Value::Null,
            recall_fusion: Value::Null,
        },
        applied.revision,
    )?;

    // Governed POST /v1/memories (X-Respire-Dedup-Gate: 1) with an explicit parent_id
    // must still intercept high-similarity merge candidates and return 422 without writing.
    let mut gated_req = Request::post("/v1/memories")
        .header(header::HOST, BOUND.to_string())
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header("X-Respire-Dedup-Gate", "1")
        .body(Body::from(serde_json::to_vec(&json!({
            "content": query_content,
            "space_id": "outline-fixture",
            "parent_id": "cand-00"
        }))?))?;
    gated_req
        .extensions_mut()
        .insert(ConnectInfo(crate::network::Peer(BOUND)));
    let gated_resp = tokio::time::timeout(WAIT, app.clone().oneshot(gated_req)).await??;
    assert_eq!(gated_resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        gated_resp.headers()[header::CONTENT_TYPE],
        "application/problem+json"
    );
    let gated_problem: Value = serde_json::from_slice(&to_bytes(gated_resp.into_body(), 256 * 1024).await?)?;
    assert_eq!(gated_problem["code"], "candidate_review_required");
    assert_eq!(gated_problem["limit"], 20);
    assert_eq!(gated_problem["truncated"], true);
    assert_eq!(gated_problem["total_candidates"], 25);
    assert!(gated_problem["next_cursor"].as_str().is_some());
    assert!(!gated_problem["candidates"]["merge"]
        .as_array()
        .context("422 candidates.merge")?
        .is_empty());

    // Governed POST /v1/memories with ordinary trivial importance skips dedup and succeeds (201).
    let mut trivial_req = Request::post("/v1/memories")
        .header(header::HOST, BOUND.to_string())
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header("X-Respire-Dedup-Gate", "1")
        .body(Body::from(serde_json::to_vec(&json!({
            "content": query_content,
            "space_id": "outline-fixture",
            "importance": "trivial"
        }))?))?;
    trivial_req
        .extensions_mut()
        .insert(ConnectInfo(crate::network::Peer(BOUND)));
    let trivial_resp = tokio::time::timeout(WAIT, app.clone().oneshot(trivial_req)).await??;
    assert_eq!(trivial_resp.status(), StatusCode::CREATED);

    // R9: Mixed snapshot (25 indexed important + 1 unindexed trivial) still returns 200 OK
    // and continues to count only the 25 eligible important candidates.
    let mixed_page = json_response(
        send(
            app,
            "POST",
            "/v1/memories/candidates",
            Some(TOKEN),
            Some(json!({"content": query_content, "space_id": "outline-fixture"})),
        )
        .await?,
        StatusCode::OK,
    )
    .await?;
    assert_eq!(mixed_page["total_candidates"], 25);

    // Mutate the library with an unindexed important memory so retrieval_revision increments;
    // old cursor must return 409 candidate_set_stale, and unindexed important still fails closed (503).
    json_response(
        send(
            app,
            "POST",
            "/v1/memories",
            Some(TOKEN),
            Some(json!({"content": "Bumps retrieval_revision", "space_id": "outline-fixture"})),
        )
        .await?,
        StatusCode::CREATED,
    )
    .await?;
    let stale = json_response(
        send(
            app,
            "POST",
            "/v1/memories/candidates",
            Some(TOKEN),
            Some(json!({"content": query_content, "space_id": "outline-fixture", "cursor": cursor1})),
        )
        .await?,
        StatusCode::CONFLICT,
    )
    .await?;
    assert_eq!(stale["code"], "candidate_set_stale");
    assert_eq!(
        send(
            app,
            "POST",
            "/v1/memories/candidates",
            Some(TOKEN),
            Some(json!({"content": query_content, "space_id": "outline-fixture"})),
        )
        .await?
        .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    Ok(())
}
