//! Additive /v1/organize/classify/* endpoints.
use super::{
    reads,
    registration::{bind, RouteSpec, Verb},
    rest_dispatch::{self, Access},
    transport::{self, invalid},
    writes::{self, write_failure},
    Problem, V1Result,
};
use axum::{
    extract::{ConnectInfo, Request, State},
    http::{header::CONTENT_TYPE, HeaderMap, StatusCode},
    response::Response,
    Router,
};
use respire_app::{input_error::InputError, MemoryEngine, MemoryTransport};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::HashSet, net::SocketAddr};

fn non_null<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClassifyRequest {
    #[serde(default, deserialize_with = "non_null")]
    limit: Option<usize>,
    #[serde(default, deserialize_with = "non_null")]
    root: Option<String>,
    #[serde(default, deserialize_with = "non_null")]
    backend: Option<String>,
    #[serde(default, deserialize_with = "non_null")]
    all: Option<bool>,
    #[serde(default, deserialize_with = "non_null")]
    causal: Option<bool>,
    #[serde(default, deserialize_with = "non_null")]
    auto: Option<bool>,
    #[serde(default, deserialize_with = "non_null")]
    space_id: Option<String>,
}

pub(super) fn routes(bound: SocketAddr) -> Router {
    let plan = bind(
        Router::new(),
        RouteSpec::new(Verb::Get, "/v1/organize/classify/plan", "getOrganizeClassifyPlan"),
        get,
    );
    bind(
        plan,
        RouteSpec::new(Verb::Post, "/v1/organize/classify", "applyOrganizeClassify"),
        post_classify,
    )
    .with_state(bound)
}

async fn get(
    State(bound): State<SocketAddr>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    let scope = transport::authorize(&parts, peer, bound).await?;
    transport::json_optional::<Value>(body, 0).await?;
    let mut query = transport::query(parts.uri.query())?;
    let space = query.remove("space_id");
    if !query.is_empty() {
        return Err(invalid());
    }
    let value = rest_dispatch::submit(scope, Access::Read, move |ctx| {
        reads::with_memory_store(ctx, space, |store, _| {
            let memories = store.all(false).map_err(write_failure)?;
            let result = crate::classify::execute(
                &memories,
                None,
                json!({
                    "mode": "preview", "limit": 50, "all": false, "root": null,
                    "max_chars": 600, "min_confidence": 0.5, "dry_run": false,
                    "samples": 5, "batch": 12, "tree_depth": 2,
                    "min_kids": 3, "segments": 0, "rounds": 5,
                }),
            )
            .map_err(write_failure)?;
            let ops: Vec<Value> = result
                .actions
                .iter()
                .map(|action| json!({"id": action.id, "parent": action.parent_id}))
                .collect();
            Ok(json!({
                "mode": "preview",
                "dry_run": false,
                "ops": ops,
                "warnings": result.warnings,
                "applied": 0,
                "summary": result.summary,
            }))
        })
    })
    .await?;
    transport::json_response(StatusCode::OK, value)
}

fn require_json_media_type(headers: &HeaderMap) -> V1Result<()> {
    let is_json = headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("application/json"));
    if !is_json {
        return Err(Problem::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported_media_type",
            "Content-Type must be application/json",
        ));
    }
    Ok(())
}

async fn post_classify(
    State(bound): State<SocketAddr>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    let scope = transport::authorize(&parts, peer, bound).await?;
    if parts.uri.query().is_some() {
        return Err(invalid());
    }
    require_json_media_type(&parts.headers)?;
    let req: ClassifyRequest = transport::json_object(body, 64 * 1024).await?;
    let limit = req.limit.unwrap_or(50);
    if !(1..=100_000).contains(&limit) {
        return Err(invalid());
    }
    if let Some(ref b) = req.backend {
        if !matches!(b.as_str(), "ds" | "jev") {
            return Err(invalid());
        }
    }
    let all = req.all.unwrap_or(false);
    let causal = req.causal.unwrap_or(false);
    let auto = req.auto.unwrap_or(false);
    let space = req.space_id.filter(|s| !s.trim().is_empty());
    let root_arg = req.root.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
    let backend_arg = req.backend;

    if auto && respire_app::service::workspace_mode() == "readonly" {
        return Err(Problem::new(
            StatusCode::FORBIDDEN,
            "workspace_readonly",
            "Workspace is read-only",
        ));
    }

    let read_space = space.clone();
    let (memories, selected_root, source_revision, backend) =
        rest_dispatch::submit(scope.clone(), Access::Read, move |ctx| {
            let selection = ctx.store.active_selection().map_err(write_failure)?;
            reads::with_memory_store(ctx, read_space, |store, _| {
                let memories = store.all(false).map_err(write_failure)?;
                let selected_root = root_arg
                    .as_deref()
                    .map(|prefix| respire_app::service::resolve_prefix(&memories, prefix))
                    .transpose()
                    .map_err(|err| {
                        if let Some(input) = err.downcast_ref::<InputError>() {
                            if input.0.starts_with("prefix is not unique") {
                                return Problem::new(
                                    StatusCode::CONFLICT,
                                    "ambiguous_prefix",
                                    "Prefix matches multiple memories",
                                );
                            }
                            return writes::missing_memory();
                        }
                        write_failure(err)
                    })?;
                let source_revision = crate::engine::classify_source_revision(&memories);
                let backend = respire_app::core_sdk::profiles::scoped(selection, || {
                    crate::engine::build_classify_backend(
                        None,
                        crate::classify::DEFAULT_MODEL,
                        false,
                        None,
                        backend_arg.as_deref(),
                    )
                })
                .map_err(|_| {
                    Problem::new(
                        StatusCode::CONFLICT,
                        "classify_backend_unconfigured",
                        "Classification backend credentials are not configured",
                    )
                })?;
                Ok((memories, selected_root, source_revision, backend))
            })
        })
        .await?;

    let mode = if auto {
        "auto"
    } else if causal {
        "causal"
    } else {
        "standard"
    };
    let backend_name = backend.name;
    let backend_base = backend.base_shown.clone();
    let backend_model = backend.model.clone();
    let scope_ids: Option<HashSet<String>> = selected_root.as_deref().map(|root_id| {
        let snapshots = respire_app::core_sdk::metadata_snapshots(&memories);
        let mut allowed = HashSet::from([root_id.to_owned()]);
        loop {
            let prev = allowed.len();
            for row in &snapshots {
                if allowed.contains(&row.parent_id) {
                    allowed.insert(row.id.clone());
                }
            }
            if allowed.len() == prev {
                break;
            }
        }
        allowed
    });
    let result = tokio::task::spawn_blocking(move || {
        crate::classify::execute(
            &memories,
            Some(&backend),
            json!({
                "mode": mode, "limit": limit, "all": all, "root": selected_root,
                "max_chars": 600, "min_confidence": 0.5, "dry_run": false,
                "samples": 5, "batch": 12, "tree_depth": 2,
                "min_kids": 3, "segments": 0, "rounds": 5,
            }),
        )
    })
    .await
    .map_err(|_| transport::unavailable())?
    .map_err(write_failure)?;

    let operations: Vec<Value> = result
        .actions
        .iter()
        .map(|action| json!({"id": action.id, "parent": action.parent_id}))
        .collect();
    let actions_to_apply = result.actions.clone();
    let mut warnings = result.warnings;
    let mut applied = 0usize;
    if auto && !actions_to_apply.is_empty() {
        if (!all && actions_to_apply.len() > limit)
            || scope_ids.as_ref().is_some_and(|allowed| {
                actions_to_apply.iter().any(|action| {
                    !allowed.contains(&action.id)
                        || (!action.parent_id.is_empty() && !allowed.contains(&action.parent_id))
                })
            })
        {
            return Err(Problem::new(
                StatusCode::CONFLICT,
                "invalid_classify_actions",
                "Classification returned actions outside the requested scope",
            ));
        }
        let keys = transport::session_keys(scope.clone()).await?;
        let (committed, reset_warning) = rest_dispatch::submit_publication(
            scope,
            move |ctx, admission| {
                reads::with_memory_store(ctx, space, |store, _| {
                    let current = store.all(false).map_err(write_failure)?;
                    if crate::engine::classify_source_revision(&current) != source_revision {
                        return Err(Problem::new(
                            StatusCode::CONFLICT,
                            "library_changed",
                            "Memory data changed during classification; retry against current library",
                        ));
                    }
                    let ids: HashSet<&str> = current.iter().map(|m| m.id.as_str()).collect();
                    let mut changed = HashSet::new();
                    for action in &actions_to_apply {
                        if !ids.contains(action.id.as_str())
                            || (!action.parent_id.is_empty() && !ids.contains(action.parent_id.as_str()))
                            || !changed.insert(action.id.as_str())
                            || action.id == action.parent_id
                        {
                            return Err(Problem::new(
                                StatusCode::CONFLICT,
                                "invalid_classify_actions",
                                "Classification returned invalid reparenting actions",
                            ));
                        }
                    }
                    if !(ctx.may_commit() && admission.admit()) {
                        return Err(transport::unavailable());
                    }
                    store
                        .write_transaction(|| {
                            let current = store.all(false)?;
                            for action in &actions_to_apply {
                                let row = current
                                    .iter()
                                    .find(|row| row.id == action.id)
                                    .ok_or_else(|| anyhow::anyhow!("classification memory disappeared"))?;
                                respire_app::metadata_gate::ensure_write(
                                    store,
                                    &MemoryEngine::open(&keys, row)?,
                                )?;
                            }
                            for action in &actions_to_apply {
                                respire_app::service::reparent(&keys, store, &action.id, &action.parent_id)?;
                            }
                            Ok(())
                        })
                        .map_err(write_failure)?;
                    let mut reset_warning = None;
                    if !actions_to_apply.is_empty() {
                        if let Err(err) = respire_app::service::counter_reset(
                            &respire_app::service::maintenance_path(),
                            &crate::util::now_stamp(),
                        ) {
                            reset_warning = Some(format!("maintenance counter reset failed: {err}"));
                        }
                        writes::notify();
                    }
                    Ok((actions_to_apply.len(), reset_warning))
                })
            },
            || {
                Problem::new(
                    StatusCode::CONFLICT,
                    "classify_outcome_unknown",
                    "Check organized memories before retrying",
                )
            },
            true,
        )
        .await?;
        applied = committed;
        if let Some(warning) = reset_warning {
            warnings.push(warning);
        }
    }

    let mut payload = json!({
        "mode": mode,
        "applied": applied,
        "summary": result.summary,
        "items": result.items,
        "ops": operations,
        "warnings": warnings,
        "backend": backend_name,
        "api_base": backend_base,
        "model": backend_model,
    });
    if let Some(report) = result.report {
        payload["report"] = serde_json::to_value(report).map_err(|_| transport::unavailable())?;
    }
    transport::json_response(StatusCode::OK, payload)
}
