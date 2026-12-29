//! Integration tests for #306: exact-revision review gate, snapshot_generation lock check, atomic revisions, and valid parent rules.
use super::*;

pub(super) const TEST: &str =
    "runtime_http::v1::operations::tests::memory_review_gate_tests::review_gate_and_atomic_revisions_on_production_router";

#[test]
fn review_gate_and_atomic_revisions_on_production_router() -> Result<()> {
    let mut reverse_only = crate::runtime_http::v1::writes::new_entry("fixture".into(), "trivial".into(), "body".into());
    reverse_only.importance = "trivial".into();
    reverse_only.superseded_by = "surviving-replacement".into();
    assert!(crate::runtime_http::v1::writes::memory_fields::relations::validate(&reverse_only, std::iter::empty()).is_err());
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
    if text.contains("exact-revision review needle") {
        vec[0] = 1.0;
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
        model: "fixture-review-gate-embed".into(),
        backend: "fixture-host-transport".into(),
        engine: Engine::Cpu,
        variant: None,
        profile: ModelProfile {
            id: "fixture-review-gate-embed".into(),
            embedding: json!({
                "model_id": "fixture-review-gate-embed",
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

pub(super) fn seed(store: &respire_app::transport::local::LocalStore, _urk: [u8; 32]) -> Result<()> {
    use respire_app::{
        core_sdk::profiles, memory::bge::BgeEmbedder, memory::search::Embedder,
    };
    profiles::set_transport(fixture_hash_transport)?;
    let selection = fixture_selection()?;
    let rev = store.memory_revision()?;
    store.activate_selection(&selection, &rev)?;
    profiles::set_active(Some(selection.clone()));
    let embedder = BgeEmbedder::load_model(&selection.model)?;

    let mut cand = crate::runtime_http::v1::writes::new_entry(
        "sse-fixture".into(),
        "Candidate A".into(),
        "exact-revision review needle candidate A".into(),
    );
    cand.id = "rev-cand-a".into();
    cand.importance = "important".into();
    store.put_entry(&cand, "sse-fixture", &cand.updated_at, false, None, &embedder.prepare(&cand)?.artifact)?;

    let mut parent = crate::runtime_http::v1::writes::new_entry(
        "sse-fixture".into(),
        "Parent Target".into(),
        "unrelated parent entry".into(),
    );
    parent.id = "rev-parent-1".into();
    parent.importance = "important".into();
    store.put_entry(&parent, "sse-fixture", &parent.updated_at, false, None, &embedder.prepare(&parent)?.artifact)?;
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

async fn send_gated_create(app: &Router, body: Value) -> Result<Response> {
    send_gated(app, "POST", "/v1/memories", Some(body)).await
}

pub(super) async fn check(app: &Router) -> Result<()> {
    let content = "exact-revision review needle";

    // 1. Gated create without review_token returns 422 with review_token.
    let blocked_resp = send_gated_create(
        app,
        json!({
            "content": content,
            "space_id": "outline-fixture",
            "importance": "important"
        }),
    )
    .await?;
    let blocked_status = blocked_resp.status();
    let blocked_bytes = to_bytes(blocked_resp.into_body(), usize::MAX).await?;
    anyhow::ensure!(
        blocked_status == StatusCode::UNPROCESSABLE_ENTITY,
        "expected 422, got {blocked_status}: {}",
        String::from_utf8_lossy(&blocked_bytes)
    );
    let blocked: Value = serde_json::from_slice(&blocked_bytes)?;
    let review_token = blocked["review_token"]
        .as_str()
        .context("expected review_token")?
        .to_owned();
    let review_session = blocked["review_session"]
        .as_str()
        .context("expected review_session")?
        .to_owned();

    // 2. Attempting create with review_token before GET /v1/memories/{id} returns 422.
    assert_eq!(
        send_gated_create(
            app,
            json!({
                "content": content,
                "space_id": "outline-fixture",
                "importance": "important",
                "review_token": review_token,
                "operation_id": "op-review-1"
            }),
        )
        .await?
        .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );

    // 2b. Un-sessioned or wrong-session GET /v1/memories/{id} does NOT satisfy review_token.
    json_response(
        request(app, "GET", "/v1/memories/rev-cand-a", Some(TOKEN)).await?,
        StatusCode::OK,
    )
    .await?;
    json_response(
        request(app, "GET", "/v1/memories/rev-cand-a?review_session=other-session", Some(TOKEN)).await?,
        StatusCode::OK,
    )
    .await?;
    assert_eq!(
        send_gated_create(
            app,
            json!({
                "content": content,
                "space_id": "outline-fixture",
                "importance": "important",
                "allow_root": true,
                "review_token": review_token,
                "operation_id": "op-review-1b"
            }),
        )
        .await?
        .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );

    // 3. Read candidate A with review_session (records session-bound read evidence and returns exact revision).
    let read_a = json_response(
        request(
            app,
            "GET",
            &format!("/v1/memories/rev-cand-a?review_session={review_session}"),
            Some(TOKEN),
        )
        .await?,
        StatusCode::OK,
    )
    .await?;
    let rev_a = read_a["evidence"]["record_revision"]
        .as_str()
        .context("expected evidence.record_revision on GET /v1/memories/{id}")?
        .to_owned();

    // Capture a valid review_token + session-bound read evidence for rev-parent-1 while the store is indexed.
    let parent_candidates = json_response(
        send(
            app,
            "POST",
            "/v1/memories/candidates",
            Some(TOKEN),
            Some(json!({ "content": "unrelated parent entry", "space_id": "outline-fixture" })),
        )
        .await?,
        StatusCode::OK,
    )
    .await?;
    let parent_review_token = parent_candidates["review_token"]
        .as_str()
        .context("parent review_token")?
        .to_owned();
    let parent_review_session = parent_candidates["review_session"]
        .as_str()
        .context("parent review_session")?
        .to_owned();
    json_response(
        request(
            app,
            "GET",
            &format!("/v1/memories/rev-parent-1?review_session={parent_review_session}"),
            Some(TOKEN),
        )
        .await?,
        StatusCode::OK,
    )
    .await?;

    // 4. Refresh review_token; omitting parent_id without allow_root=true in a non-empty library returns 422 parent_required.
    let refreshed = json_response(
        send(
            app,
            "POST",
            "/v1/memories/candidates",
            Some(TOKEN),
            Some(json!({ "content": content, "space_id": "outline-fixture" })),
        )
        .await?,
        StatusCode::OK,
    )
    .await?;
    let renewed_token = refreshed["review_token"]
        .as_str()
        .context("renewed review_token")?
        .to_owned();
    assert_ne!(review_token, renewed_token);
    assert_eq!(
        send_gated_create(
            app,
            json!({
                "content": content,
                "space_id": "outline-fixture",
                "importance": "important",
                "review_token": review_token.clone(),
                "operation_id": "op-missing-root-auth"
            }),
        )
        .await?
        .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let created = json_response(
        send_gated_create(
            app,
            json!({
                "content": content,
                "space_id": "outline-fixture",
                "importance": "important",
                "allow_root": true,
                "review_token": review_token.clone(),
                "operation_id": "op-review-replay"
            }),
        )
        .await?,
        StatusCode::CREATED,
    )
    .await?;
    let replayed = json_response(
        send_gated_create(
            app,
            json!({
                "content": content,
                "space_id": "outline-fixture",
                "importance": "important",
                "allow_root": true,
                "review_token": renewed_token,
                "operation_id": "op-review-replay"
            }),
        )
        .await?,
        StatusCode::CREATED,
    )
    .await?;
    assert_eq!(replayed["id"], created["id"]);

    // 5. Governed PATCH without expected_revision (including no-op / whitespace) -> 422 revision_required; stale -> 409; with rev_a -> 200.
    for body in [
        json!({}),
        json!({ "expected_revision": "   " }),
        json!({ "content": "exact-revision review needle updated to B" }),
    ] {
        let resp = send_gated(app, "PATCH", "/v1/memories/rev-cand-a", Some(body)).await?;
        assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let err: Value = serde_json::from_slice(&to_bytes(resp.into_body(), usize::MAX).await?)?;
        assert_eq!(err["code"], "revision_required");
    }
    let stale_patch = send(
        app,
        "PATCH",
        "/v1/memories/rev-cand-a",
        Some(TOKEN),
        Some(json!({
            "content": "exact-revision review needle updated to B",
            "expected_revision": "stale-rev"
        })),
    )
    .await?;
    assert_eq!(stale_patch.status(), StatusCode::CONFLICT);
    let stale_patch_err: Value =
        serde_json::from_slice(&to_bytes(stale_patch.into_body(), usize::MAX).await?)?;
    assert_eq!(stale_patch_err["code"], "memory_changed");
    let unchanged_a = json_response(
        request(app, "GET", "/v1/memories/rev-cand-a", Some(TOKEN)).await?,
        StatusCode::OK,
    )
    .await?;
    assert_eq!(unchanged_a["content"], "exact-revision review needle candidate A");
    json_response(
        send(
            app,
            "PATCH",
            "/v1/memories/rev-cand-a",
            Some(TOKEN),
            Some(json!({
                "content": "exact-revision review needle updated to B",
                "expected_revision": rev_a.clone()
            })),
        )
        .await?,
        StatusCode::OK,
    )
    .await?;

    // 6. read-A / change-to-B / attempt-create with old review_token -> 409 candidate_set_stale.
    let stale_create = send_gated_create(
        app,
        json!({
            "content": content,
            "space_id": "outline-fixture",
            "importance": "important",
            "review_token": review_token,
            "operation_id": "op-review-stale"
        }),
    )
    .await?;
    assert_eq!(stale_create.status(), StatusCode::CONFLICT);

    // 7. parent-deleted-after-review -> gated create with reviewed parent_id rejected (404/409) before commit.
    assert_eq!(
        request(app, "DELETE", "/v1/memories/rev-parent-1", Some(TOKEN))
            .await?
            .status(),
        StatusCode::NO_CONTENT
    );
    let deleted_parent_status = send_gated_create(
        app,
        json!({
            "content": "unrelated parent entry",
            "space_id": "outline-fixture",
            "parent_id": "rev-parent-1",
            "importance": "important",
            "review_token": parent_review_token
        }),
    )
    .await?
    .status();
    assert!(
        matches!(deleted_parent_status, StatusCode::NOT_FOUND | StatusCode::CONFLICT),
        "expected 404 or 409 for deleted parent after review, got {deleted_parent_status}"
    );

    // 8. Governed merge without source_revisions -> 422 revision_required; stale source_revisions -> 409 memory_changed.
    assert_eq!(
        send_gated(
            app,
            "POST",
            "/v1/memories/merge",
            Some(json!({
                "ids": ["rev-cand-a"],
                "content": "merged content",
                "space_id": "outline-fixture"
            })),
        )
        .await?
        .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        send(
            app,
            "POST",
            "/v1/memories/merge",
            Some(TOKEN),
            Some(json!({
                "ids": ["rev-cand-a"],
                "content": "merged content",
                "space_id": "outline-fixture",
                "source_revisions": { "rev-cand-a": rev_a }
            })),
        )
        .await?
        .status(),
        StatusCode::CONFLICT
    );
    Ok(())
}
