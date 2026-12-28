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
    for (model, variant) in [
        ("granite-97m-r2", "quint8_avx2"),
        ("bge-base-zh-v1.5", "quantized"),
        ("granite-311m-r2", "standard"),
        ("m3", "fp16"),
    ] {
        assert!(resolve_candidate(model, Engine::Cpu, Some(variant.into())).is_err());
    }
    for (model, variant) in [("granite-311m-r2", "quint8_avx2"), ("m3", "quantized")] {
        let (selection, _) = resolve_candidate(model, Engine::Cpu, None)
            .unwrap_or_else(|_| panic!("expected default candidate {model}"));
        assert_eq!(selection.variant.as_deref(), Some(variant));
    }
    assert!(resolve_candidate("granite-311m-r2", Engine::Cpu, Some("bad-variant".into())).is_err());
    let Ok((granite, _managed)) = resolve_candidate("granite-311m-r2", Engine::Cpu, Some("quint8_avx2".into())) else {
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

#[test]
fn authenticated_probe_and_delete_enforce_contract_and_fail_closed() -> anyhow::Result<()> {
    use anyhow::Context;
    use sha2::{Digest, Sha256};
    const CHILD: &str = "RSRS_MODEL_ACTIONS_LOOPBACK_CHILD";
    const WAIT: std::time::Duration = std::time::Duration::from_secs(5);
    const TOKEN: &str = "fixture-model-actions-bearer";

    if std::env::var_os(CHILD).is_none() {
        let dir = tempfile::tempdir()?;
        let data_dir = dir.path().canonicalize()?.join("main");
        std::fs::create_dir_all(&data_dir)?;
        let out = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "runtime_http::v1::model_actions::tests::authenticated_probe_and_delete_enforce_contract_and_fail_closed",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .env("RSRS_CORE_TEST_MODE", "1")
            .env("RSRS_DATA_DIR", &data_dir)
            .env_remove("RSRS_DEFAULT_DATA_DIR")
            .env_remove("RSRS_RPC_TOKEN")
            .env_remove("RSRS_ADDR")
            .env_remove("RSRS_TOKEN")
            .env_remove("RSRS_LANG")
            .output()?;
        anyhow::ensure!(
            out.status.success(),
            "loopback child failed\n{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        return Ok(());
    }

    let root = respire_app::service::data_dir();
    let token_path = crate::net_rpc::token_path();
    std::fs::create_dir_all(token_path.parent().context("token parent")?)?;
    std::fs::write(&token_path, TOKEN)?;
    let (password, _urk, salt, wrapped, nonce) = respire_app::auth::new_vault_v4()?;
    let session = respire_app::auth::write_session_json(&json!({
        "user": "model-actions-fixture",
        "vault_version": 4,
        "kdf_salt": salt,
        "urk_nonce": nonce,
        "wrapped_urk": wrapped,
    }))?;
    respire_app::auth::supply_runtime_session(respire_protocol::credentials::RuntimeUnlock {
        schema_version: respire_protocol::credentials::CREDENTIAL_SCHEMA_V,
        profile: root.canonicalize()?,
        session_sha256: format!("{:x}", Sha256::digest(std::fs::read(&session)?)),
        instance_id: "fixture-model-actions".into(),
        generation: 1,
        super_password: Some(password),
        login_password: None,
        legacy_secret: None,
        provider_credentials: Vec::new(),
    })?;

    crate::runtime_http::migrate_fixture_library()?;
    let store = respire_app::service::open_store()?;
    let mut active = respire_app::embedding::default_selection()?;
    active.generation = respire_app::core_sdk::profiles::generation_key_for_profile(&active)?;
    store.activate_selection(&active, &store.memory_revision()?)?;
    drop(store);
    let (stop, stopped) = std::sync::mpsc::channel::<()>();
    let (ready, started) = std::sync::mpsc::channel();
    let profile = root.clone();
    let dispatcher = std::thread::spawn(move || -> anyhow::Result<()> {
        let lock = respire_app::lock::LibraryLock::acquire(&profile, WAIT)?;
        let (store, _) = respire_app::service::open_runtime_store(&lock)?;
        let mut dispatch = crate::runtime_http::start_owner_dispatch().context("owner dispatch")?;
        ready.send(())?;
        while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) =
            stopped.recv_timeout(std::time::Duration::from_millis(5))
        {
            dispatch.tick(Some(&store), &lock);
        }
        Ok(())
    });
    started.recv_timeout(WAIT)?;

    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let run = rt.block_on(async {
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let addr = socket.local_addr()?;
        crate::rpc_serve::mark_http_fixture_ready();
        let server = tokio::spawn(async move {
            axum::serve(
                crate::network::Listener(socket),
                crate::runtime_http::router(addr)
                    .into_make_service_with_connect_info::<crate::network::Peer>(),
            )
            .await
        });
        let post = move |path: &str, body: Value| -> anyhow::Result<(u16, Value)> {
            let url = format!("http://{addr}{path}");
            match ureq::post(&url)
                .timeout(WAIT)
                .set("Authorization", &format!("Bearer {TOKEN}"))
                .send_json(body)
            {
                Ok(resp) => Ok((resp.status(), resp.into_json()?)),
                Err(ureq::Error::Status(status, resp)) => Ok((status, resp.into_json()?)),
                Err(err) => Err(err.into()),
            }
        };
        let check = tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
        let (s, b) = post("/v1/models/probe", json!({"model_id":"granite-311m-r2","engine":"mlx"}))?;
        assert_eq!((s, b["code"].as_str()), (400, Some("invalid_model")));

        let (s, b) = post("/v1/models/delete", json!({"model_id":"unknown-model"}))?;
        assert_eq!((s, b["code"].as_str()), (400, Some("invalid_model")));

        let (s, b) = post("/v1/models/delete", json!({"model_id":"m3","variant":"bad-variant"}))?;
        assert_eq!((s, b["code"].as_str()), (400, Some("invalid_model")));

        let (s, b) = post("/v1/models/probe", json!({"model_id":"granite-311m-r2","variant":"quint8_avx2","engine":"cpu"}))?;
        assert_eq!((s, b["code"].as_str()), (404, Some("model_weights_missing")));

        let (s, b) = post("/v1/models/delete", json!({"model_id":"granite-311m-r2","variant":"quint8_avx2"}))?;
        assert_eq!((s, b["code"].as_str()), (409, Some("active_model")));

        let held = ModelSwitchReservation::reserve("busy-op".into())?.context("hold busy")?;
        let (s, b) = post("/v1/models/delete", json!({"model_id":"m3","variant":"quantized"}))?;
        assert_eq!((s, b["code"].as_str()), (409, Some("operation_in_progress")));
        drop(held);

        let (s, b) = post("/v1/models/delete", json!({"model_id":"m3","variant":"quantized"}))?;
        assert_eq!((s, b["code"].as_str()), (404, Some("model_weights_missing")));

        let (sel, _managed_root) = resolve_candidate("m3", Engine::Cpu, Some("quantized".into()))
            .map_err(|p| anyhow::anyhow!("resolve failed: {}", p.body()))?;
        let w_res = sel.profile.weights.as_ref().context("weights")?;
        let w_path = w_res.path.clone();
        let t_path = sel.profile.tokenizer.as_ref().context("tokenizer")?.path.clone();
        if let Some(parent) = w_path.parent() { std::fs::create_dir_all(parent)?; }
        if let Some(parent) = t_path.parent() { std::fs::create_dir_all(parent)?; }
        std::fs::write(&w_path, b"candidate-weights")?;
        std::fs::write(&t_path, b"{}")?;

        assert!(crate::rpc_serve::ensure_switch_probed(None, &sel).is_err());
        let (s, b) = post("/v1/models/probe", json!({"model_id":"m3","variant":"quantized","engine":"cpu"}))?;
        assert_eq!(s, 200);
        assert_eq!(b["ok"], true);
        assert_eq!(b["model_id"], "m3");
        assert_eq!(b["variant"], "quantized");
        assert_eq!(b["engine"], "cpu");
        assert_eq!(b["provider"], "deterministic_test");
        assert_eq!(b["dimensions"], 1024);
        assert_eq!(b["error"], Value::Null);
        assert!(crate::rpc_serve::ensure_switch_probed(None, &sel).is_ok());

        let registry_file = respire_app::service::main_data_dir().join("embedding-profiles-v1.json");
        let mut tuned = sel.profile.clone();
        tuned.embedding["max_tokens"] = json!(128);
        tuned.onnx["custom_probe_flag"] = json!(true);
        std::fs::write(&registry_file, serde_json::to_vec(&json!({
            "models": { "m3": tuned },
            "backends": {},
            "configured_variants": { "m3": { "quantized": tuned } }
        }))?)?;
        let local_reg = embedding::registry()?;
        let local_target = embedding::select_from_registry(
            Choice { model: "m3".into(), backend: "onnx".into(), engine: Engine::Cpu, variant: Some("quantized".into()) },
            &local_reg,
        )?;
        assert!(crate::rpc_serve::ensure_switch_probed(None, &local_target).is_err());
        let (s, b) = post("/v1/models/probe", json!({"model_id":"m3","variant":"quantized","engine":"cpu"}))?;
        assert_eq!((s, b["ok"].as_bool()), (200, Some(true)));
        assert!(crate::rpc_serve::ensure_switch_probed(None, &local_target).is_ok());

        let mut custom = sel.profile.clone();
        custom.id = "custom-local-probe".into();
        custom.embedding["model_id"] = json!("custom-local-probe");
        let mut configured = sel.profile.clone();
        configured.embedding["max_tokens"] = json!(64);
        std::fs::write(&registry_file, serde_json::to_vec(&json!({
            "models": { "custom-local-probe": custom, "m3": configured },
            "backends": {}
        }))?)?;
        let local_default_reg = embedding::registry()?;
        let local_default_target = embedding::select_from_registry(
            Choice { model: "m3".into(), backend: "onnx".into(), engine: Engine::Cpu, variant: None },
            &local_default_reg,
        )?;
        assert!(crate::rpc_serve::ensure_switch_probed(None, &local_default_target).is_err());
        let (s, b) = post("/v1/models/probe", json!({"model_id":"m3","engine":"cpu"}))?;
        assert_eq!((s, b["ok"].as_bool()), (200, Some(true)));
        assert!(crate::rpc_serve::ensure_switch_probed(None, &local_default_target).is_ok());

        let (s, b) = post("/v1/models/probe", json!({"model_id":"custom-local-probe","engine":"cpu"}))?;
        assert_eq!((s, b["ok"].as_bool(), b["model_id"].as_str()), (200, Some(true), Some("custom-local-probe")));
        let (s, b) = post("/v1/models/delete", json!({"model_id":"custom-local-probe"}))?;
        assert_eq!((s, b["code"].as_str()), (400, Some("invalid_model")));
        std::fs::remove_file(&registry_file)?;

        let cat_url = format!("http://{addr}/v1/models/catalog");
        let cat: Value = ureq::get(&cat_url).timeout(WAIT).set("Authorization", &format!("Bearer {TOKEN}")).call()?.into_json()?;
        assert_eq!(cat["active_model_id"], "granite-311m-r2");

        // Unmanaged override path outside managed model root MUST be rejected before unlink.
        let outside = respire_app::service::main_data_dir().join("outside-unmanaged.onnx");
        std::fs::write(&outside, b"must-not-delete")?;
        let mut hijacked = sel.profile.clone();
        if let Some(w) = hijacked.weights.as_mut() { w.path = outside.clone(); }
        std::fs::write(&registry_file, serde_json::to_vec(&json!({
            "models": { "m3": hijacked },
            "backends": {},
            "configured_variants": { "m3": { "quantized": hijacked } }
        }))?)?;
        let (s, b) = post("/v1/models/delete", json!({"model_id":"m3","variant":"quantized"}))?;
        assert_eq!((s, b["code"].as_str()), (400, Some("invalid_model")));
        assert!(outside.exists());
        std::fs::remove_file(&registry_file)?;

        let (s, b) = post("/v1/models/delete", json!({"model_id":"m3","variant":"quantized"}))?;
        assert_eq!(s, 200);
        assert_eq!(b["model_id"], "m3");
        assert_eq!(b["freed_bytes"], 17);
        assert!(!w_path.exists());
        assert!(t_path.exists());

        std::fs::write(&w_path, b"protected-by-corrupt-registry")?;
        std::fs::write(&registry_file, b"{invalid")?;
        let (s, b) = post("/v1/models/delete", json!({"model_id":"m3","variant":"quantized"}))?;
        assert_eq!((s, b["code"].as_str()), (503, Some("runtime_unavailable")));
        assert!(w_path.exists());
            Ok(())
        }).await?;
        server.abort();
        check
    });
    let _ = stop.send(());
    let _ = dispatcher.join();
    run
}
