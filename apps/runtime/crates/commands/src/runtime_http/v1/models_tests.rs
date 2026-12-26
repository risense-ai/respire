use super::*;
use respire_app::core_sdk::profiles::{BackendProfile, ModelProfile, Resource};
use serde_json::json;

fn profile(id: &str) -> ModelProfile {
    let asset = Resource {
        path: "synthetic-local-secret-path".into(),
        size: 1,
        sha256: "ab".repeat(32),
        download: None,
    };
    ModelProfile {
        id: id.to_owned(),
        embedding: json!({
            "model_id":"fixture", "revision":"immutable", "dimensions":3,
            "max_tokens":64, "pooling":"cls", "normalize":true,
            "query_prefix":"", "document_prefix":""
        }),
        onnx: json!({"input_ids":"input_ids"}),
        weights: Some(asset.clone()),
        tokenizer: Some(asset),
        companions: Vec::new(),
        isolate_engines: false,
    }
}

#[test]
fn catalog_projects_only_verified_engine_and_public_fields() -> Result<()> {
    let mut registry = Registry::default();
    for id in ["m3", "m3-mlx"] {
        registry.models.insert(id.to_owned(), profile(id));
    }
    registry.backends.insert(
        "onnx".into(),
        BackendProfile {
            id: "onnx".into(),
            backend: "onnx".into(),
            native: None,
            provider: None,
            protocol: None,
            endpoint: None,
            keyring_service: Some("synthetic-keyring-private".into()),
            keyring_account: None,
        },
    );
    let value = serde_json::to_value(project_catalog("m3".to_owned(), &registry))?;
    assert_eq!(value["active_model_id"], "m3");
    assert_eq!(value["models"][0]["engines"][0]["available"], true);
    assert_eq!(value["models"][0]["engines"][2]["available"], false);
    assert_eq!(value["models"][1]["engines"][0]["available"], false);
    assert!(!value.to_string().contains("synthetic-"));

    let temp = tempfile::tempdir()?;
    let store = LocalStore::open(&temp.path().join("fixture.db"))?;
    let mut selected = profile("m3");
    let weights = temp.path().join("weights.onnx");
    let tokenizer = temp.path().join("tokenizer.json");
    std::fs::write(&weights, b"x")?;
    std::fs::write(&tokenizer, b"y")?;
    selected
        .weights
        .as_mut()
        .ok_or_else(|| anyhow::anyhow!("fixture weights"))?
        .path = weights.clone();
    selected
        .tokenizer
        .as_mut()
        .ok_or_else(|| anyhow::anyhow!("fixture tokenizer"))?
        .path = tokenizer.clone();
    let selection = Selection {
        model: "m3".to_owned(),
        backend: "onnx".to_owned(),
        engine: Engine::Cpu,
        variant: None,
        profile: selected,
        backend_profile: registry.backends["onnx"].clone(),
        generation: "fixture".to_owned(),
    };
    store.meta_set(
        respire_app::core_sdk::profiles::ACTIVE_SELECTION_KEY,
        &serde_json::to_string(&selection)?,
    )?;
    let assets = active_assets(&store).map_err(|problem| anyhow::anyhow!("{problem:?}"))?;
    assert_eq!(assets["active_model_id"], "m3");
    assert_eq!(assets["locked"], true);
    assert_eq!(
        assets["active_paths"],
        json!([weights.canonicalize()?, tokenizer.canonicalize()?,])
    );
    Ok(())
}

#[test]
fn persisted_retired_selections_reopen_and_report_active_assets() -> Result<()> {
    use anyhow::Context;
    use respire_app::core_sdk::profiles::ACTIVE_SELECTION_KEY;

    let temp = tempfile::tempdir()?;
    let weights = temp.path().join("legacy.onnx");
    let tokenizer = temp.path().join("tokenizer.json");
    std::fs::write(&weights, b"x")?;
    std::fs::write(&tokenizer, b"y")?;
    let registry = embedding::builtin_registry()?;
    for (id, variant) in [
        ("granite-97m-r2", Some("quint8_avx2")),
        ("bge-base-zh-v1.5", Some("quantized")),
        ("granite-311m-r2", Some("standard")),
        ("m3", Some("fp16")),
        ("bge-small-zh-v1.5", None),
        ("m3", None),
    ] {
        let path = temp.path().join(format!("{id}-{}.db", variant.unwrap_or("legacy")));
        let mut selected = profile(id);
        selected.weights.as_mut().context("weights")?.path = weights.clone();
        selected.tokenizer.as_mut().context("tokenizer")?.path = tokenizer.clone();
        let mut selection = Selection {
            model: id.to_owned(),
            backend: "onnx".to_owned(),
            engine: Engine::Cpu,
            variant: variant.map(str::to_owned),
            profile: selected,
            backend_profile: registry.backends["onnx"].clone(),
            generation: String::new(),
        };
        selection.validate()?;
        selection.generation = respire_app::core_sdk::profiles::generation_key_for_profile(&selection)?;
        let saved = serde_json::to_string(&selection)?;
        let store = LocalStore::open(&path)?;
        store.meta_set(ACTIVE_SELECTION_KEY, &saved)?;
        drop(store);

        let store = LocalStore::open_with_model_default(&path, || {
            anyhow::bail!("existing selection must never be replaced")
        })?;
        let loaded = store.active_selection()?.context("persisted selection")?;
        loaded.validate()?;
        assert_eq!(serde_json::to_string(&loaded)?, saved);
        assert_eq!(store.active_generation_key()?, selection.generation);
        let catalog = serde_json::to_value(catalog(&store)?)?;
        assert_eq!(catalog["active_model_id"], id);
        assert_eq!(catalog["models"].as_array().context("catalog models")?
            .iter().map(|model| model["id"].as_str()).collect::<Vec<_>>(),
            [Some("granite-311m-r2"), Some("m3")]);
        let assets = active_assets(&store).map_err(|p| anyhow::anyhow!("{p:?}"))?;
        assert_eq!(assets["active_model_id"], id);
        assert_eq!(assets["locked"], true);
        assert_eq!(assets["active_paths"], json!([weights.canonicalize()?, tokenizer.canonicalize()?]));
    }
    Ok(())
}
