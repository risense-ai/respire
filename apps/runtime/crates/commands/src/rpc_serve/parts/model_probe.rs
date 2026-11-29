use super::*;
use respire_app::{
    core_sdk::{model_probe, onnx::Engine, profiles::Selection},
    embedding,
};
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{LazyLock, Mutex},
    time::UNIX_EPOCH,
};

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct ProbeKey {
    model: String,
    variant: String,
    engine: &'static str,
    weights: (PathBuf, u64, u128),
    tokenizer: (PathBuf, u64, u128),
    companions: Vec<(PathBuf, u64, u128)>,
    embedding_json: String,
    onnx_json: String,
}

static VERIFIED_PROBES: LazyLock<Mutex<HashSet<ProbeKey>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

fn engine_tag(engine: Engine) -> &'static str {
    match engine {
        Engine::Cpu => "cpu",
        Engine::Gpu => "gpu",
        Engine::Npu => "npu",
    }
}

fn canonical_model_id(id: &str) -> &str {
    if id == "bge-m3" {
        "m3"
    } else {
        id
    }
}

fn canonical_variant(selection: &Selection) -> &str {
    match selection.variant.as_deref() {
        Some(value) => value,
        None if embedding::variants(&selection.model).is_empty() => "quantized",
        None => "",
    }
}

fn file_stamp(path: &std::path::Path) -> Option<(PathBuf, u64, u128)> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let canonical = std::fs::canonicalize(path)
        .or_else(|_| std::path::absolute(path))
        .ok()?;
    let modified_ns = meta
        .modified()
        .ok()
        .and_then(|ts| ts.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    Some((canonical, meta.len(), modified_ns))
}

fn probe_key(selection: &Selection) -> Option<ProbeKey> {
    let weights = file_stamp(&selection.profile.weights.as_ref()?.path)?;
    let tokenizer = file_stamp(&selection.profile.tokenizer.as_ref()?.path)?;
    let companions = selection
        .profile
        .companions
        .iter()
        .map(|resource| file_stamp(&resource.path))
        .collect::<Option<Vec<_>>>()?;
    Some(ProbeKey {
        model: canonical_model_id(&selection.model).to_owned(),
        variant: canonical_variant(selection).to_owned(),
        engine: engine_tag(selection.engine),
        weights,
        tokenizer,
        companions,
        embedding_json: serde_json::to_string(&selection.profile.embedding).ok()?,
        onnx_json: serde_json::to_string(&selection.profile.onnx).ok()?,
    })
}

fn record_probe(selection: &Selection, passed: bool) {
    let model = canonical_model_id(&selection.model);
    let variant = canonical_variant(selection);
    let engine = engine_tag(selection.engine);
    if let Ok(mut slot) = VERIFIED_PROBES.lock() {
        slot.retain(|entry| {
            !(entry.model == model && entry.variant == variant && entry.engine == engine)
        });
        if passed {
            if let Some(key) = probe_key(selection) {
                slot.insert(key);
            }
        }
    }
}

pub(crate) fn probe_candidate_selection(selection: &Selection, dimensions: usize) -> Value {
    let report = model_probe::run(selection, dimensions);
    record_probe(selection, report["ok"] == true);
    report
}

pub(crate) fn ensure_switch_probed(
    active: Option<&Selection>,
    target: &Selection,
) -> Result<()> {
    if target.backend_profile.backend != "onnx" {
        return Ok(());
    }
    let Some(target_key) = probe_key(target) else {
        anyhow::bail!(
            "probe_required: candidate weights, tokenizer, or companions are unavailable; run load and inference test first"
        );
    };
    if active.and_then(probe_key).as_ref() == Some(&target_key) {
        return Ok(());
    }
    anyhow::ensure!(
        VERIFIED_PROBES
            .lock()
            .is_ok_and(|slot| slot.contains(&target_key)),
        "probe_required: load and inference test must pass for this model, variant, and engine before switching"
    );
    Ok(())
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    model: String,
    variant: Option<String>,
    #[serde(default)]
    engine: Engine,
    weights_path: Option<PathBuf>,
    tokenizer_path: Option<PathBuf>,
    companion_paths: Option<Vec<PathBuf>>,
    dimensions: Option<usize>,
    max_tokens: Option<u64>,
    query_prefix: Option<String>,
    pad_token_id: Option<u32>,
    granite: Option<bool>,
}

pub(super) fn respond(request: &RpcRequest) -> RpcResponse {
    let started = Instant::now();
    let raw = request
        .args
        .first()
        .context("model probe argument 0 must contain JSON")
        .and_then(|wire| serde_json::from_str::<Value>(wire).context("invalid model probe JSON"));
    let mut report = match raw
        .as_ref()
        .map_err(|error| anyhow::anyhow!("{error:#}"))
        .and_then(|value| probe(serde_json::from_value(value.clone())?))
    {
        Ok(value) => value,
        Err(error) => {
            let fields = raw.as_ref().ok();
            let get = |key| {
                fields
                    .and_then(|value| value.get(key))
                    .filter(|value| value.is_string())
            };
            json!({
                "ok":false,"model":get("model"),"variant":get("variant"),"engine":get("engine"),
                "execution_provider":null,"device":null,"dimensions":null,"vector_norm":null,
                "load_ms":null,"inference_ms":null,"weights_path":get("weights_path"),
                "os":std::env::consts::OS,"arch":std::env::consts::ARCH,
                "error_code":"invalid_candidate","error":format!("{error:#}"),
                "diagnostic_log":format!("Candidate selection rejected: {error:#}"),
            })
        }
    };
    report["total_ms"] = json!(started.elapsed().as_secs_f64() * 1000.0);
    report["runtime_version"] = json!(bin_version());
    let mut response = status_response(request);
    response.envelope = Some(ResultEnvelope::new(
        "model.probe",
        OutputStatus::Ok,
        report,
        Vec::new(),
    ));
    response
}

fn probe(input: Input) -> Result<Value> {
    let choice = || embedding::Choice {
        model: input.model.clone(),
        backend: "onnx".to_owned(),
        engine: input.engine,
        variant: input.variant.clone().filter(|value| !value.trim().is_empty()),
    };
    let (mut selection, configured) = match embedding::select_from_registry(choice(), &embedding::builtin_registry()?) {
        Ok(selection) => {
            let configured = (input.weights_path.is_none() || input.tokenizer_path.is_none())
                .then(|| embedding::select(choice()))
                .transpose()?;
            (selection, configured)
        }
        Err(err) if input.weights_path.is_none() && input.tokenizer_path.is_none() => {
            let selection = embedding::select(choice()).or_else(|_| {
                embedding::select(embedding::Choice {
                    variant: None,
                    ..choice()
                })
            }).map_err(|_| err)?;
            (selection, None)
        }
        Err(err) => return Err(err),
    };
    let configured = configured.as_ref().map(|selection| &selection.profile);
    let assets = &mut selection.profile;
    if let Some(configured_profile) = configured {
        assets.embedding = configured_profile.embedding.clone();
        assets.onnx = configured_profile.onnx.clone();
    }
    let weights = assets
        .weights
        .as_mut()
        .context("candidate has no weights")?;
    let tokenizer = assets
        .tokenizer
        .as_mut()
        .context("candidate has no tokenizer")?;
    let path = |resource: &_, other: Option<&respire_app::core_sdk::profiles::Resource>| {
        let resource: &respire_app::core_sdk::profiles::Resource = resource;
        other
            .filter(|other| {
                other.size == resource.size && other.sha256.eq_ignore_ascii_case(&resource.sha256)
            })
            .map_or_else(|| resource.path.clone(), |other| other.path.clone())
    };
    weights.path = input.weights_path.unwrap_or_else(|| {
        path(weights, configured.and_then(|profile| profile.weights.as_ref()))
    });
    tokenizer.path = input.tokenizer_path.unwrap_or_else(|| {
        path(tokenizer, configured.and_then(|profile| profile.tokenizer.as_ref()))
    });
    weights.path = std::path::absolute(&weights.path)?;
    tokenizer.path = std::path::absolute(&tokenizer.path)?;
    if let Some(paths) = input.companion_paths {
        anyhow::ensure!(
            paths.len() == assets.companions.len(),
            "wrong number of companion paths"
        );
        for (resource, path) in assets.companions.iter_mut().zip(paths) {
            resource.path = std::path::absolute(path)?;
        }
    } else {
        for resource in &mut assets.companions {
            resource.path = weights.path.with_file_name("model.onnx_data");
        }
    }
    if let Some(tokens) = input.max_tokens {
        assets.embedding["max_tokens"] = json!(tokens);
    }
    if let Some(prefix) = input.query_prefix {
        assets.embedding["query_prefix"] = json!(prefix);
    }
    if let Some(pad) = input.pad_token_id {
        assets.embedding["pad_token_id"] = json!(pad);
    }
    if let Some(granite) = input.granite {
        if granite {
            assets
                .onnx
                .as_object_mut()
                .context("ONNX inputs missing")?
                .remove("token_type_ids");
        } else {
            assets.onnx["token_type_ids"] = json!("token_type_ids");
        }
    }
    let dimensions = input.dimensions.unwrap_or(usize::try_from(
        assets.embedding["dimensions"]
            .as_u64()
            .context("model dimensions missing")?,
    )?);
    anyhow::ensure!(
        (1..=65536).contains(&dimensions),
        "invalid expected dimensions"
    );
    Ok(probe_candidate_selection(&selection, dimensions))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::Path, process::Command};

    fn with_probe_root(test: &str, check: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
        const CHILD_ROOT: &str = "RSRS_MODEL_PROBE_TEST_ROOT";
        if let Some(root) = std::env::var_os(CHILD_ROOT) {
            return check(Path::new(&root));
        }
        let (_, test) = test.split_once("::").context("test path missing crate prefix")?;
        let root = tempfile::tempdir()?;
        let output = Command::new(std::env::current_exe()?)
            .args(["--exact", test, "--nocapture"])
            .env(CHILD_ROOT, root.path())
            .env("RSRS_DATA_DIR", root.path())
            .env("RSRS_CORE_TEST_MODE", "1")
            .env_remove("RSRS_DEFAULT_DATA_DIR")
            .output()?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        anyhow::ensure!(
            output.status.success() && stdout.contains("1 passed"),
            "model probe test child failed\n{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr),
        );
        Ok(())
    }

    fn request(input: &Value) -> Result<RpcRequest> {
        Ok(serde_json::from_value(json!({
            "v": PROTOCOL_V, "id": "probe-test", "method": "model.probe",
            "args": [input.to_string()],
        }))?)
    }

    #[test]
    fn explicit_paths_ignore_invalid_registry() -> Result<()> {
        with_probe_root(concat!(module_path!(), "::explicit_paths_ignore_invalid_registry"), |root| {
            fs::write(root.join("embedding-profiles-v1.json"), b"invalid JSON")?;
            let weights = root.join("candidate.onnx");
            let tokenizer = root.join("candidate-tokenizer.json");
            let companion = root.join("candidate.data");
            for path in [&weights, &tokenizer, &companion] {
                fs::write(path, b"candidate fixture")?;
            }
            let mut input = json!({
                "model": "m3", "variant": "fp32", "engine": "cpu",
                "weights_path": weights, "tokenizer_path": tokenizer,
                "companion_paths": [companion],
            });
            let run = |input: &Value| -> Result<Value> {
                Ok(respond(&request(input)?)
                    .envelope
                    .context("probe envelope missing")?
                    .summary)
            };
            let result = run(&input)?;
            assert_eq!(result["ok"], true, "{result}");
            assert_eq!(result["weights_path"], json!(std::path::absolute(&weights)?));
            let base = Selection {
                model: "m3".to_owned(),
                backend: "onnx".to_owned(),
                engine: Engine::Cpu,
                variant: Some("fp32".to_owned()),
                profile: respire_app::core_sdk::profiles::ModelProfile {
                    id: "m3".to_owned(),
                    embedding: json!({"dimensions": 1024, "max_tokens": 512}),
                    onnx: json!({"input_ids": "input_ids"}),
                    weights: Some(respire_app::core_sdk::profiles::Resource {
                        path: weights.clone(), size: 1, sha256: String::new(), download: None,
                    }),
                    tokenizer: Some(respire_app::core_sdk::profiles::Resource {
                        path: tokenizer.clone(), size: 1, sha256: String::new(), download: None,
                    }),
                    companions: vec![respire_app::core_sdk::profiles::Resource {
                        path: companion.clone(), size: 1, sha256: String::new(), download: None,
                    }],
                    isolate_engines: false,
                },
                backend_profile: respire_app::core_sdk::profiles::BackendProfile {
                    id: "onnx".to_owned(), backend: "onnx".to_owned(), native: None,
                    provider: None, protocol: None, endpoint: None, keyring_service: None, keyring_account: None,
                },
                generation: String::new(),
            };
            let mut tuned = base.clone();
            tuned.profile.embedding["max_tokens"] = json!(128);
            record_probe(&base, true);
            assert!(ensure_switch_probed(None, &base).is_ok());
            assert!(ensure_switch_probed(None, &tuned).is_err());
            assert!(ensure_switch_probed(Some(&base), &tuned).is_err());
            fs::write(&weights, b"modified candidate fixture")?;
            assert!(ensure_switch_probed(None, &base).is_err());
            input["tokenizer_path"] = Value::Null;
            assert_eq!(run(&input)?["error_code"], "invalid_candidate");
            Ok(())
        })
    }

    #[test]
    fn dispatch_rejects_paused_model_probe() -> Result<()> {
        with_probe_root(concat!(module_path!(), "::dispatch_rejects_paused_model_probe"), |root| {
            let maintenance = root.join("runtime/autostart");
            fs::create_dir_all(&maintenance)?;
            fs::write(maintenance.join("maintenance.json"), br#"{"phase":"Paused"}"#)?;
            let (jobs, _) = std::sync::mpsc::channel();
            let response = dispatch_validated(request(&Value::Null)?, &jobs);
            assert!(!response.ok);
            assert_eq!(response.code.as_deref(), Some("runtime_maintenance"));
            Ok(())
        })
    }
}
