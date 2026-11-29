use super::*;
use respire_app::core_sdk::profiles::{BackendProfile, ACTIVE_SELECTION_KEY};
use respire_app::transport::local::LocalStore;

fn test_selection(model: &str, variant: Option<&str>, weights: &Path, tokenizer: &Path) -> Selection {
    let mut profile = ModelProfile {
        id: model.to_owned(),
        embedding: json!({"dimensions": 3, "max_tokens": 16}),
        onnx: json!({"input_ids": "input_ids"}),
        weights: None,
        tokenizer: None,
        companions: Vec::new(),
        isolate_engines: false,
    };
    profile.weights = Some(respire_app::core_sdk::profiles::Resource {
        path: weights.to_path_buf(),
        size: 4,
        sha256: "aa".repeat(32),
        download: None,
    });
    profile.tokenizer = Some(respire_app::core_sdk::profiles::Resource {
        path: tokenizer.to_path_buf(),
        size: 3,
        sha256: "bb".repeat(32),
        download: None,
    });
    Selection {
        model: model.to_owned(),
        backend: "onnx".to_owned(),
        engine: Engine::Cpu,
        variant: variant.map(str::to_owned),
        profile,
        backend_profile: BackendProfile {
            id: "onnx".into(),
            backend: "onnx".into(),
            native: None,
            provider: None,
            protocol: None,
            endpoint: None,
            keyring_service: None,
            keyring_account: None,
        },
        generation: "fixture".to_owned(),
    }
}

#[test]
fn parse_engine_and_resolve_candidate_enforce_contract() {
    assert_eq!(parse_engine(None).ok(), Some(Engine::Cpu));
    assert_eq!(parse_engine(Some("gpu")).ok(), Some(Engine::Gpu));
    assert_eq!(parse_engine(Some("npu")).ok(), Some(Engine::Npu));
    assert!(parse_engine(Some("mlx")).is_err());
    assert!(parse_engine(Some("tpu")).is_err());

    assert!(resolve_candidate("unknown-model", Engine::Cpu, None).is_err());
    assert!(resolve_candidate("bge-m3-distill-8l", Engine::Cpu, None).is_err());
    assert!(resolve_candidate("granite-311m-r2", Engine::Cpu, Some("bad-variant".into())).is_err());
    let Ok(granite) = resolve_candidate("granite-311m-r2", Engine::Cpu, Some("quint8_avx2".into())) else {
        panic!("expected valid granite-311m-r2 candidate");
    };
    assert_eq!(granite.model, "granite-311m-r2");
    assert_eq!(granite.variant.as_deref(), Some("quint8_avx2"));
}

#[test]
fn selection_conflicts_protect_active_variant_and_shared_paths() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let w1 = dir.path().join("q4.onnx");
    let w2 = dir.path().join("fp32.onnx");
    let companion = dir.path().join("model.onnx_data");
    let tok = dir.path().join("tokenizer.json");
    std::fs::write(&w1, b"w1")?;
    std::fs::write(&w2, b"w2")?;
    std::fs::write(&companion, b"comp")?;
    std::fs::write(&tok, b"tk")?;

    let active = test_selection("granite-311m-r2", Some("quint8_avx2"), &w1, &tok);
    let same = test_selection("granite-311m-r2", Some("quint8_avx2"), &w1, &tok);
    let other_variant = test_selection("granite-311m-r2", Some("fp32"), &w2, &tok);
    let shared_path = test_selection("granite-97m-r2", Some("fp32"), &w1, &tok);
    let mut active_with_companion = test_selection("bge-m3", Some("fp32"), &w1, &tok);
    active_with_companion.profile.companions.push(respire_app::core_sdk::profiles::Resource {
        path: companion.clone(),
        size: 4,
        sha256: "cc".repeat(32),
        download: None,
    });
    let mut shared_companion = test_selection("granite-97m-r2", Some("fp32"), &w2, &tok);
    shared_companion.profile.companions.push(respire_app::core_sdk::profiles::Resource {
        path: companion,
        size: 4,
        sha256: "cc".repeat(32),
        download: None,
    });
    assert!(selection_conflicts(&active, &same));
    assert!(!selection_conflicts(&active, &other_variant));
    assert!(selection_conflicts(&active, &shared_path));
    assert!(selection_conflicts(&active_with_companion, &shared_companion));

    let store = LocalStore::open(&dir.path().join("store.db"))?;
    assert!(store.active_selection()?.is_none());
    store.meta_set(ACTIVE_SELECTION_KEY, &serde_json::to_string(&active)?)?;
    assert_eq!(store.active_selection()?.map(|s| s.model), Some("granite-311m-r2".into()));
    Ok(())
}

#[test]
fn probe_response_projection_matches_openapi_fields() {
    let dir = Path::new("fixture");
    let selection = test_selection("granite-311m-r2", Some("quint8_avx2"), &dir.join("w"), &dir.join("t"));
    let ok_raw = json!({
        "ok": true,
        "execution_provider": "CPUExecutionProvider",
        "load_ms": 12.5,
        "inference_ms": 3.4,
        "dimensions": 768,
        "vector_norm": 1.0,
        "diagnostic_log": "Probe succeeded",
    });
    let mapped = probe_response_json(&ok_raw, &selection);
    assert_eq!(mapped["ok"], true);
    assert_eq!(mapped["model_id"], "granite-311m-r2");
    assert_eq!(mapped["variant"], "quint8_avx2");
    assert_eq!(mapped["engine"], "cpu");
    assert_eq!(mapped["provider"], "CPUExecutionProvider");
    assert_eq!(mapped["error"], Value::Null);

    let err_raw = json!({ "ok": false, "diagnostic_log": "Missing weights" });
    let mapped_err = probe_response_json(&err_raw, &selection);
    assert_eq!(mapped_err["ok"], false);
    assert_eq!(mapped_err["error"]["status"], 500);
    assert_eq!(mapped_err["error"]["code"], "model_probe_failed");
}
