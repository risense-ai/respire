//! Typed HTTP v1 routes for candidate model probing and non-active weight deletion.
use super::{
    operations::model_switch,
    problem::{Problem, V1Result},
    registration::{bind, RouteSpec, Verb},
    rest_dispatch, transport,
};
use crate::rpc_serve::ModelSwitchReservation;
use axum::{
    extract::{ConnectInfo, Request, State},
    http::{Method, StatusCode},
    response::Response,
    Router,
};
use respire_app::{
    core_sdk::{onnx::Engine, profiles::{ModelProfile, Selection}},
    embedding::{self, Choice},
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{net::SocketAddr, path::{Path, PathBuf}, time::Duration};
use uuid::Uuid;

#[cfg(test)]
#[path = "model_actions_tests.rs"]
mod tests;

#[derive(Clone, Copy)]
enum Action {
    Probe,
    Delete,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProbeRequest {
    model_id: String,
    engine: Option<String>,
    variant: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeleteRequest {
    model_id: String,
    variant: Option<String>,
}

pub(super) fn routes(bound: SocketAddr) -> Router {
    let mut router = Router::new();
    for (path, operation_id, action) in [
        ("/v1/models/probe", "probeModel", Action::Probe),
        ("/v1/models/delete", "deleteModelWeight", Action::Delete),
    ] {
        router = bind(
            router,
            RouteSpec::new(Verb::Post, path, operation_id),
            move |State(bound): State<SocketAddr>,
                  ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
                  request: Request| handle(action, bound, peer, request),
        );
    }
    router
        .method_not_allowed_fallback(super::method_not_allowed)
        .with_state(bound)
}

async fn handle(
    action: Action,
    bound: SocketAddr,
    peer: SocketAddr,
    request: Request,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    if parts.method != Method::POST {
        return Err(super::method_not_allowed().await);
    }
    let scope = transport::authorize(&parts, peer, bound).await?;
    if parts.uri.query().is_some() {
        return Err(transport::invalid());
    }
    match action {
        Action::Probe => probe(scope, transport::json(body, 8192).await?).await,
        Action::Delete => delete_weight(scope, transport::json(body, 8192).await?).await,
    }
}

fn invalid_model(title: &'static str) -> Problem {
    Problem::new(StatusCode::BAD_REQUEST, "invalid_model", title)
}

fn missing_weights(title: &'static str) -> Problem {
    Problem::new(StatusCode::NOT_FOUND, "model_weights_missing", title)
}

fn parse_engine(raw: Option<&str>) -> V1Result<Engine> {
    match raw {
        None | Some("cpu") => Ok(Engine::Cpu),
        Some("gpu") => Ok(Engine::Gpu),
        Some("npu") => Ok(Engine::Npu),
        Some(_) => Err(invalid_model("Invalid model, variant, or engine")),
    }
}

fn resolve_candidate(
    model_id: &str,
    engine: Engine,
    variant: Option<String>,
) -> V1Result<(Selection, PathBuf)> {
    if model_id.trim().is_empty() || model_id == "bge-m3-distill-8l" {
        return Err(invalid_model("Invalid model, variant, or engine"));
    }
    let make_choice = || Choice {
        model: model_id.to_owned(),
        backend: "onnx".to_owned(),
        engine,
        variant: variant.clone(),
    };
    let builtin = embedding::builtin_registry().map_err(|_| transport::unavailable())?;
    let mut selection = embedding::select_from_registry(make_choice(), &builtin)
        .map_err(|_| invalid_model("Invalid model, variant, or engine"))?;
    let managed_root = selection
        .profile
        .tokenizer
        .as_ref()
        .and_then(|t| t.path.parent())
        .or_else(|| selection.profile.weights.as_ref().and_then(|w| w.path.parent()))
        .map(Path::to_path_buf)
        .ok_or_else(|| invalid_model("Invalid model, variant, or engine"))?;
    let local_registry = embedding::registry().map_err(|_| transport::unavailable())?;
    if let Ok(local) = embedding::select_from_registry(make_choice(), &local_registry) {
        selection.profile.embedding = local.profile.embedding.clone();
        selection.profile.onnx = local.profile.onnx.clone();
        if let (Some(target_w), Some(local_w)) = (selection.profile.weights.as_mut(), local.profile.weights.as_ref()) {
            if local_w.size == target_w.size && local_w.sha256.eq_ignore_ascii_case(&target_w.sha256) {
                target_w.path = local_w.path.clone();
            }
        }
        if let (Some(target_t), Some(local_t)) = (selection.profile.tokenizer.as_mut(), local.profile.tokenizer.as_ref()) {
            if local_t.size == target_t.size && local_t.sha256.eq_ignore_ascii_case(&target_t.sha256) {
                target_t.path = local_t.path.clone();
            }
        }
        for target_c in &mut selection.profile.companions {
            if let Some(local_c) = local
                .profile
                .companions
                .iter()
                .find(|c| c.size == target_c.size && c.sha256.eq_ignore_ascii_case(&target_c.sha256))
            {
                target_c.path = local_c.path.clone();
            } else if let (Some(weights_dir), Some(file_name)) = (
                local.profile.weights.as_ref().and_then(|w| w.path.parent()),
                target_c.path.file_name(),
            ) {
                target_c.path = weights_dir.join(file_name);
            }
        }
    }
    Ok((selection, managed_root))
}

fn resolve_probe_candidate(
    model_id: &str,
    engine: Engine,
    variant: Option<String>,
) -> V1Result<Selection> {
    if model_id.trim().is_empty() || model_id == "bge-m3-distill-8l" {
        return Err(invalid_model("Invalid model, variant, or engine"));
    }
    if let Ok((selection, _)) = resolve_candidate(model_id, engine, variant.clone()) {
        return Ok(selection);
    }
    let local_registry = embedding::registry().map_err(|_| transport::unavailable())?;
    let selection = embedding::select_from_registry(
        Choice {
            model: model_id.to_owned(),
            backend: "onnx".to_owned(),
            engine,
            variant,
        },
        &local_registry,
    )
    .map_err(|_| invalid_model("Invalid model, variant, or engine"))?;
    if selection.backend_profile.backend != "onnx" {
        return Err(invalid_model("Invalid model, variant, or engine"));
    }
    Ok(selection)
}

fn validate_managed_delete_path(path: &Path, managed_root: &Path) -> V1Result<()> {
    super::operations::check_model_path(managed_root)
        .map_err(|_| invalid_model("Invalid model or variant"))?;
    super::operations::check_model_path(path)
        .map_err(|_| invalid_model("Invalid model or variant"))?;
    if !path.starts_with(managed_root) {
        return Err(invalid_model("Invalid model or variant"));
    }
    if managed_root.exists() {
        if let Some(parent) = path.parent().filter(|p| p.exists()) {
            let root_canon = std::fs::canonicalize(managed_root)
                .map_err(|_| invalid_model("Invalid model or variant"))?;
            let parent_canon = std::fs::canonicalize(parent)
                .map_err(|_| invalid_model("Invalid model or variant"))?;
            if !parent_canon.starts_with(&root_canon) {
                return Err(invalid_model("Invalid model or variant"));
            }
        }
    }
    Ok(())
}

fn is_regular_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_file())
}

fn probe_response_json(raw: &Value, selection: &Selection) -> Value {
    let ok = raw.get("ok").and_then(Value::as_bool).unwrap_or(false);
    let log = raw
        .get("diagnostic_log")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("Candidate probe completed");
    let mut out = serde_json::Map::new();
    out.insert("ok".into(), json!(ok));
    out.insert("model_id".into(), json!(selection.model));
    if let Some(variant) = &selection.variant {
        out.insert("variant".into(), json!(variant));
    }
    out.insert("engine".into(), json!(selection.engine));
    if let Some(provider) = raw.get("execution_provider").and_then(Value::as_str) {
        out.insert("provider".into(), json!(provider));
    }
    for (src, dst) in [("load_ms", "load_ms"), ("inference_ms", "inference_ms"), ("vector_norm", "norm")] {
        if let Some(val) = raw.get(src).and_then(Value::as_f64) {
            out.insert(dst.into(), json!(val));
        }
    }
    if let Some(dims) = raw.get("dimensions").and_then(Value::as_u64) {
        out.insert("dimensions".into(), json!(dims));
    }
    out.insert("diagnostic_log".into(), json!(log));
    let err = if ok {
        Value::Null
    } else {
        Problem::new(StatusCode::INTERNAL_SERVER_ERROR, "model_probe_failed", "Candidate inference probe failed").body()
    };
    out.insert("error".into(), err);
    Value::Object(out)
}

async fn probe(scope: transport::RestScope, input: ProbeRequest) -> V1Result<Response> {
    let engine = parse_engine(input.engine.as_deref())?;
    let scope_for_check = scope.clone();
    let selection =
        rest_dispatch::submit(scope_for_check, rest_dispatch::Access::Read, move |_ctx| {
            model_switch::check_mode().map_err(|_| transport::unavailable())?;
            resolve_probe_candidate(&input.model_id, engine, input.variant)
        })
        .await?;

    let (Some(weights), Some(tokenizer)) = (&selection.profile.weights, &selection.profile.tokenizer) else {
        return Err(missing_weights("Candidate weights not installed"));
    };
    super::operations::check_model_path(&weights.path)
        .map_err(|_| invalid_model("Invalid model, variant, or engine"))?;
    super::operations::check_model_path(&tokenizer.path)
        .map_err(|_| invalid_model("Invalid model, variant, or engine"))?;
    for companion in &selection.profile.companions {
        super::operations::check_model_path(&companion.path)
            .map_err(|_| invalid_model("Invalid model, variant, or engine"))?;
    }
    if !is_regular_file(&weights.path)
        || !is_regular_file(&tokenizer.path)
        || selection.profile.companions.iter().any(|c| !is_regular_file(&c.path))
    {
        return Err(missing_weights("Candidate weights not installed"));
    }

    let dimensions = selection
        .profile
        .embedding
        .get("dimensions")
        .and_then(Value::as_u64)
        .and_then(|d| usize::try_from(d).ok())
        .filter(|&d| (1..=65536).contains(&d))
        .ok_or_else(|| invalid_model("Invalid model, variant, or engine"))?;

    let probe_selection = selection.clone();
    let raw = tokio::time::timeout(
        Duration::from_secs(180),
        tokio::task::spawn_blocking(move || crate::rpc_serve::probe_candidate_selection(&probe_selection, dimensions)),
    )
    .await
    .map_err(|_| transport::unavailable())?
    .map_err(|_| transport::unavailable())?;
    if !scope.bearer_is_current() {
        return Err(transport::unauthorized());
    }
    transport::json_response(StatusCode::OK, probe_response_json(&raw, &selection))
}

fn normalized_model(id: &str) -> &str {
    if id == "bge-m3" { "m3" } else { id }
}

fn paths_overlap(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    matches!(
        (std::fs::canonicalize(a), std::fs::canonicalize(b)),
        (Ok(ca), Ok(ct)) if ca == ct
    )
}

fn selection_conflicts(active: &Selection, target: &Selection) -> bool {
    let active_files = profile_weight_files(&active.profile);
    let target_files = profile_weight_files(&target.profile);
    if active_files
        .iter()
        .any(|af| target_files.iter().any(|tf| paths_overlap(af, tf)))
    {
        return true;
    }
    if normalized_model(&active.model) != normalized_model(&target.model) {
        return false;
    }
    match (&active.variant, &target.variant) {
        (Some(a), Some(b)) => a == b,
        _ => true,
    }
}

fn profile_weight_files(profile: &ModelProfile) -> Vec<&Path> {
    let mut paths = Vec::new();
    if let Some(weights) = &profile.weights {
        paths.push(weights.path.as_path());
    }
    for companion in &profile.companions {
        paths.push(companion.path.as_path());
    }
    paths
}

async fn delete_weight(scope: transport::RestScope, input: DeleteRequest) -> V1Result<Response> {
    rest_dispatch::submit(scope, rest_dispatch::Access::Write, move |ctx| {
        model_switch::check_mode().map_err(|_| transport::unavailable())?;
        let (target, managed_root) = resolve_candidate(&input.model_id, Engine::Cpu, input.variant)?;
        let _reservation = ModelSwitchReservation::reserve(Uuid::new_v4().to_string())
            .map_err(|_| transport::unavailable())?
            .ok_or_else(|| {
                Problem::new(
                    StatusCode::CONFLICT,
                    "operation_in_progress",
                    "In-flight model operation prevents deleting weights",
                )
            })?;

        let active = ctx.store.active_selection().map_err(|_| transport::unavailable())?;
        let pending = ctx.store.pending_selection().map_err(|_| transport::unavailable())?;
        if pending.as_ref().is_some_and(|sel| selection_conflicts(sel, &target)) {
            return Err(Problem::new(
                StatusCode::CONFLICT,
                "operation_in_progress",
                "In-flight model operation prevents deleting weights",
            ));
        }
        let implicit_active = match &active {
            None => {
                let retrieval = ctx.store.retrieval_model().map_err(|_| transport::unavailable())?;
                normalized_model(&retrieval) == normalized_model(&target.model)
            }
            Some(_) => false,
        };
        if implicit_active || active.as_ref().is_some_and(|sel| selection_conflicts(sel, &target)) {
            return Err(Problem::new(
                StatusCode::CONFLICT,
                "active_model",
                "Active model weights cannot be deleted",
            ));
        }

        let mut deleted_paths = Vec::new();
        let mut freed_bytes: u64 = 0;
        let mut removals = Vec::new();
        for path in profile_weight_files(&target.profile) {
            validate_managed_delete_path(path, &managed_root)?;
            match std::fs::symlink_metadata(path) {
                Ok(meta) if meta.file_type().is_file() => removals.push((path.to_path_buf(), meta.len())),
                Ok(_) => return Err(invalid_model("Invalid model or variant")),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return Err(transport::unavailable()),
            }
        }
        if removals.is_empty() {
            return Err(missing_weights("Model weights not installed"));
        }
        for (path, len) in removals {
            std::fs::remove_file(&path).map_err(|_| transport::unavailable())?;
            if let Some(text) = path.to_str() {
                deleted_paths.push(text.to_owned());
            }
            freed_bytes = freed_bytes.saturating_add(len);
        }
        let mut payload = serde_json::Map::new();
        payload.insert("model_id".into(), json!(target.model));
        if let Some(variant) = target.variant {
            payload.insert("variant".into(), json!(variant));
        }
        payload.insert("deleted_paths".into(), json!(deleted_paths));
        payload.insert("freed_bytes".into(), json!(freed_bytes));
        transport::json_response(StatusCode::OK, Value::Object(payload))
    })
    .await
}
