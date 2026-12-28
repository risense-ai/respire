use super::{
    events, fs, json, json_response, production_router_fixture, request, send, service, thread,
    Context, Result, Router, StatusCode, Value, TOKEN, WAIT,
};
use futures_util::StreamExt;
use respire_app::{embedding, transport::local::LocalStore};
use sha2::{Digest, Sha256};

pub(super) const TEST: &str =
    "runtime_http::v1::operations::tests::model_switch_tests::switch_uses_serving_store_and_rolls_back";
const MODEL: &str = "synthetic-cpu";
const BAD_MODEL: &str = "synthetic-invalid-onnx";
const CANCELLED_MODEL: &str = "synthetic-cancelled";
const PATH: &str = "/v1/models/switch";

#[path = "model_switch_shadow_tests.rs"]
mod shadow;
#[path = "model_switch_keyless_tests.rs"]
mod keyless;

#[test]
fn switch_uses_serving_store_and_rolls_back() -> Result<()> {
    production_router_fixture(TEST)
}

pub(super) fn seed(store: &LocalStore, _urk: [u8; 32]) -> Result<()> {
    use respire_app::memory::search::{Embedder, HashingEmbedder};
    struct FixtureIndex(String);
    impl Embedder for FixtureIndex {
        fn model_name(&self) -> &str { &self.0 }
        fn dims(&self) -> usize { 256 }
        fn prepare(&self, entry: &respire_app::MemoryEntry) -> Result<respire_app::core_sdk::Prepared> {
            HashingEmbedder::default().prepare(entry)
        }
    }
    // ONNX opset 13, Identity of one float initializer shaped [1, 4].
    let weights = hex::decode(concat!(
        "08093a8a010a1c0a0566697865641209656d62656464696e6722084964656e74697479120973796e7468657469632a1f0801",
        "0804100122100000803f000000000000000000000000420566697865645a210a09696e7075745f69647312140a120807120e",
        "0a0208010a081206746f6b656e73621b0a09656d62656464696e67120e0a0c080112080a0208010a0208044202100d",
    ))?;
    let tokenizer = br#"{"version":"1.0","model":{"type":"WordLevel","vocab":{"[UNK]":0},"unk_token":"[UNK]"}}"#;
    let resource = |name: &str, bytes: &[u8]| -> Result<Value> {
        let path = service::data_dir().join(name);
        fs::write(&path, bytes)?;
        Ok(json!({"path":path,"size":bytes.len(),"sha256":format!("{:x}", Sha256::digest(bytes))}))
    };
    let good = resource("synthetic.onnx", &weights)?;
    let bad = resource("invalid.onnx", b"invalid synthetic ONNX")?;
    let tokenizer = resource("fixture-tokenizer.json", tokenizer)?;
    for (id, weights) in [(MODEL, &good), (BAD_MODEL, &bad), (CANCELLED_MODEL, &good)] {
        embedding::configure(embedding::Configure {
            backend_profile: None,
            model_profile: Some(serde_json::from_value(json!({
                "id": id,
                "embedding": {"model_id": id, "revision": "fixture-r1", "dimensions": 4,
                    "max_tokens": 32, "pooling": "sentence_embedding", "normalize": true,
                    "query_prefix": "", "document_prefix": "", "pad_token_id": 0,
                    "pad_to_max_tokens": false},
                "onnx": {"input_ids": "input_ids", "output": "embedding"},
                "weights": weights, "tokenizer": tokenizer,
            }))?),
        })?;
    }
    assert!(store.has_structured_records()?);
    let index = FixtureIndex(store.retrieval_model()?);
    let entry = super::super::super::writes::new_entry(
        "sse-fixture".to_owned(),
        "Synthetic title".to_owned(),
        "Synthetic body".to_owned(),
    );
    store.put_record(&respire_protocol::LocalRecord::from_entry(&entry, "sse-fixture"))?;
    store.index_record(&entry.id, &index)?;
    let mut diary = super::super::super::writes::new_entry(
        "sse-fixture".to_owned(),
        "Synthetic diary".to_owned(),
        "[09:00] Synthetic diary fragment\n[10:00] Second synthetic diary fragment".to_owned(),
    );
    diary.importance = "trivial".to_owned();
    store.put_record(&respire_protocol::LocalRecord::from_entry(&diary, "sse-fixture"))?;
    store.index_record(&diary.id, &index)?;
    Ok(())
}

pub(super) async fn check_routes(app: &Router) -> Result<()> {
    keyless::remove_credentials()?;
    let post = |token, body| send(app, "POST", PATH, token, Some(body));
    assert_eq!(
        post(None, json!({"model_id":MODEL})).await?.status(),
        StatusCode::UNAUTHORIZED
    );
    for body in [
        json!({"model_id":"missing-profile"}),
        json!({"model_id":MODEL,"engine":"gpu"}),
        json!({"model_id":MODEL,"variant":"missing-variant"}),
    ] {
        assert_eq!(
            post(Some(TOKEN), body).await?.status(),
            StatusCode::BAD_REQUEST
        );
    }
    service::set_workspace_mode("readonly")?;
    assert_eq!(
        post(Some(TOKEN), json!({"model_id":MODEL})).await?.status(),
        StatusCode::FORBIDDEN
    );
    service::set_workspace_mode("normal")?;
    let unprobed = post(Some(TOKEN), json!({"model_id":MODEL})).await?;
    assert_eq!(unprobed.status(), StatusCode::CONFLICT);
    assert_eq!(
        json_response(unprobed, StatusCode::CONFLICT).await?["code"],
        "probe_required"
    );
    probe_model(MODEL, "quantized", "cpu")?;
    probe_model(CANCELLED_MODEL, "quantized", "cpu")?;
    check_diary_sse(app).await?;
    let active = request(app, "GET", "/v1/models/active-assets", Some(TOKEN)).await?;
    assert_eq!(
        json_response(active, StatusCode::OK).await?["active_model_id"],
        MODEL
    );
    check_model_probe()?;

    let (release, wait) = std::sync::mpsc::channel();
    let (locked, ready) = std::sync::mpsc::channel();
    let gate = thread::spawn(move || {
        respire_app::core_sdk::profiles::exclusive(|| {
            locked.send(())?;
            wait.recv_timeout(WAIT)?;
            Ok(())
        })
    });
    ready.recv_timeout(WAIT)?;
    let operation = accept(app, CANCELLED_MODEL).await?;
    tokio::time::timeout(WAIT, async {
        loop {
            let reply = request(app, "GET", &operation, Some(TOKEN)).await?;
            let state = json_response(reply, StatusCode::OK).await?;
            if state["progress_percent"]
                .as_u64()
                .is_some_and(|percent| percent >= 5)
            {
                return Ok::<_, anyhow::Error>(());
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await??;
    assert_eq!(
        post(Some(TOKEN), json!({"model_id":MODEL})).await?.status(),
        StatusCode::CONFLICT
    );
    let cancel = request(app, "DELETE", &operation, Some(TOKEN)).await?;
    assert_eq!(
        json_response(cancel, StatusCode::ACCEPTED).await?["state"],
        "running"
    );
    release.send(())?;
    gate.join()
        .map_err(|_| anyhow::anyhow!("fixture model gate panicked"))??;
    finish(app, &operation, "cancelled").await?;

    let bad_probe = run_probe_rpc(
        json!({"model":BAD_MODEL,"variant":"quantized","engine":"cpu","dimensions":384}),
    )?;
    assert_eq!(bad_probe["ok"], false);
    let rejected = post(Some(TOKEN), json!({"model_id":BAD_MODEL})).await?;
    assert_eq!(rejected.status(), StatusCode::CONFLICT);
    assert_eq!(
        json_response(rejected, StatusCode::CONFLICT).await?["code"],
        "probe_required"
    );
    let active = request(app, "GET", "/v1/models/active-assets", Some(TOKEN)).await?;
    assert_eq!(
        json_response(active, StatusCode::OK).await?["active_model_id"],
        MODEL
    );
    shadow::check_live_shadow(app).await?;
    keyless::check_nonshadow(app).await?;
    Ok(())
}

pub(super) fn run_probe_rpc(input: Value) -> Result<Value> {
    let reply = crate::rpc_serve::legacy_model_fixture("model.probe", vec![input.to_string()])?;
    anyhow::ensure!(reply.ok, "probe RPC failed: {reply:?}");
    Ok(reply.envelope.context("probe result")?.summary)
}

pub(super) fn probe_model(model: &str, variant: &str, engine: &str) -> Result<()> {
    let summary = run_probe_rpc(json!({"model":model,"variant":variant,"engine":engine}))?;
    anyhow::ensure!(
        summary["ok"] == true,
        "expected probe pass for {model}: {summary}"
    );
    Ok(())
}

fn check_model_probe() -> Result<()> {
    let store = LocalStore::open_existing(&service::database_path(&service::data_dir())?)?;
    let incumbent = serde_json::to_value(store.active_selection()?)?;
    let index = store.active_generation_key()?;
    let revision = store.retrieval_revision()?;
    let native_generation = respire_app::core_sdk::worker::generation();
    let root = service::data_dir();
    let mut input = json!({
        "model":"granite-311m-r2", "variant":"quint8_avx2", "engine":"gpu",
        "weights_path":root.join("synthetic.onnx"), "tokenizer_path":root.join("fixture-tokenizer.json"),
    });
    let result = run_probe_rpc(input.clone())?;
    assert_eq!(result["ok"], true);
    assert_eq!(result["engine"], "gpu");
    assert_eq!(result["execution_provider"], "deterministic_test");
    assert_eq!(result["dimensions"], 768);
    assert!((result["vector_norm"].as_f64().context("vector norm")? - 1.0).abs() < 1e-6);
    input["dimensions"] = json!(384);
    let result = run_probe_rpc(input.clone())?;
    assert_eq!(result["ok"], false);
    assert_eq!(result["error_code"], "invalid_embedding");
    input["weights_path"] = json!(root.join("missing.onnx"));
    let result = run_probe_rpc(input)?;
    assert_eq!(result["error_code"], "asset_verification_failed");
    assert!(result["diagnostic_log"]
        .as_str()
        .is_some_and(|log| log.contains("missing.onnx")));
    assert_eq!(serde_json::to_value(store.active_selection()?)?, incumbent);
    assert_eq!(store.active_generation_key()?, index);
    assert_eq!(store.retrieval_revision()?, revision);
    assert!(store.pending_selection()?.is_none());
    assert_eq!(
        respire_app::core_sdk::worker::generation(),
        native_generation
    );
    Ok(())
}

async fn accept(app: &Router, model: &str) -> Result<String> {
    let response = send(
        app,
        "POST",
        PATH,
        Some(TOKEN),
        Some(json!({"model_id":model})),
    )
    .await?;
    let body = json_response(response, StatusCode::ACCEPTED).await?;
    assert_eq!(body["status"], "pending");
    let id = body["operation_id"].as_str().context("operation id")?;
    uuid::Uuid::parse_str(id)?;
    Ok(format!("/v1/operations/{id}"))
}

async fn check_diary_sse(app: &Router) -> Result<()> {
    use super::super::state::DiaryProgressGuard;

    // Pause before diary work so the operation ID can own its gate before publishing.
    let (checkpoint, resume) = crate::rpc_serve::pause_after_checkpoint(MODEL)?;
    let operation = accept(app, MODEL).await?;
    tokio::task::spawn_blocking(move || checkpoint.recv_timeout(WAIT)).await??;
    let (release, receiver) = std::sync::mpsc::channel();
    let id = operation.rsplit('/').next().context("operation id")?;
    let _gate = DiaryProgressGuard::new(id.to_owned(), receiver)?;
    let mut stream = events(app, &operation, TOKEN)
        .await?
        .into_body()
        .into_data_stream();
    resume.send(())?;
    let mut previous_revision = 0;
    let mut first = false;
    tokio::time::timeout(WAIT, async {
        while let Some(chunk) = stream.next().await {
            let chunk = chunk?;
            let frame = std::str::from_utf8(&chunk)?;
            let Some(data) = frame.lines().find_map(|line| line.strip_prefix("data: ")) else {
                continue;
            };
            let data: Value = serde_json::from_str(data)?;
            assert_eq!(data["event"], "progress", "{frame}");
            let status = &data["data"];
            if status["phase"] != "switch-diary"
                || status["done"].as_u64().is_none_or(|done| done == 0)
            {
                continue;
            }
            let revision = frame
                .lines()
                .find_map(|line| line.strip_prefix("id: "))
                .context("diary SSE revision")?
                .parse::<u64>()?;
            assert!(revision > previous_revision);
            previous_revision = revision;
            assert_eq!(status["state"], "running");
            let final_count = status.get("total").is_some();
            if final_count {
                assert!(first);
                assert_eq!(status["done"], 2);
                assert_eq!(status["total"], 2);
                assert_eq!(status["progress_percent"], 99);
            } else {
                if !first {
                    assert_eq!(status["done"], 1);
                }
                assert_eq!(status["progress_percent"], 80);
                first = true;
            }
            let reply = request(app, "GET", &operation, Some(TOKEN)).await?;
            assert_eq!(json_response(reply, StatusCode::OK).await?, *status);
            release.send(())?;
            if final_count {
                return Ok::<_, anyhow::Error>(());
            }
        }
        anyhow::bail!("SSE closed before the final diary count")
    })
    .await
    .context("waiting for diary SSE")??;
    drop(stream);
    finish(app, &operation, "completed").await
}

async fn finish(app: &Router, operation: &str, state: &str) -> Result<()> {
    let response = events(app, operation, TOKEN).await?;
    let mut stream = response.into_body().into_data_stream();
    let mut bytes = Vec::new();
    while let Some(chunk) = tokio::time::timeout(WAIT, stream.next())
        .await
        .with_context(|| {
            let received = String::from_utf8_lossy(&bytes);
            format!(
                "model switch SSE stalled while waiting for {state} or EOF. Received: {received}"
            )
        })?
    {
        let chunk = chunk?;
        anyhow::ensure!(
            bytes.len() + chunk.len() <= 8192,
            "model switch SSE exceeds 8192 bytes"
        );
        bytes.extend_from_slice(&chunk);
    }
    let wire = std::str::from_utf8(&bytes)?;
    assert!(
        wire.lines().any(|line| line == format!("event: {state}")),
        "{wire}"
    );
    let reply = request(app, "GET", operation, Some(TOKEN)).await?;
    let body = json_response(reply, StatusCode::OK).await?;
    assert_eq!(body["kind"], "model_switch");
    assert_eq!(body["state"], state);
    for field in ["phase", "done", "total", "message"] {
        assert!(body.get(field).is_none());
    }
    Ok(())
}

pub(super) fn check_store(store: &LocalStore) -> Result<()> {
    let selection = store.active_selection()?.context("active model")?;
    assert_eq!(selection.model, MODEL);
    assert!(!selection.generation.is_empty());
    assert_eq!(store.retrieval_model()?, MODEL);
    assert!(!store.index_pending(MODEL)?);
    assert!(store.pending_selection()?.is_none());
    assert!(store.meta_get("embedding_pending_task_v1")?.is_none());
    assert!(!respire_app::diary::needs_rebuild(store)?);
    Ok(())
}
