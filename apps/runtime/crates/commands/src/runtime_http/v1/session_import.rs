//! Additive /v1/sessions/import/* endpoints.
use super::{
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
use serde::Deserialize;
use serde_json::{json, Value};
use std::net::SocketAddr;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApplyRequest {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    since: Option<String>,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

pub(super) fn routes(bound: SocketAddr) -> Router {
    let targets = bind(
        Router::new(),
        RouteSpec::new(Verb::Get, "/v1/sessions/import/targets", "listSessionImportTargets"),
        get_targets,
    );
    let preview = bind(
        targets,
        RouteSpec::new(Verb::Get, "/v1/sessions/import/preview", "previewSessionImport"),
        get_preview,
    );
    bind(
        preview,
        RouteSpec::new(Verb::Post, "/v1/sessions/import/apply", "applySessionImport"),
        post_apply,
    )
    .with_state(bound)
}

async fn get_targets(
    State(bound): State<SocketAddr>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    let scope = transport::authorize(&parts, peer, bound).await?;
    transport::json_optional::<Value>(body, 0).await?;
    if parts.uri.query().is_some() {
        return Err(invalid());
    }
    let value = rest_dispatch::submit(scope, Access::Read, move |_| {
        let sources = respire_app::session_import::source_list();
        let installed = sources.iter().filter(|source| source.installed).count();
        let targets: Vec<Value> = sources
            .iter()
            .map(|source| {
                json!({
                    "id": source.id,
                    "name": source.name,
                    "installed": source.installed,
                    "roots": source.roots.iter().map(|path| path.display().to_string()).collect::<Vec<_>>(),
                })
            })
            .collect();
        Ok(json!({
            "count": sources.len(),
            "installed": installed,
            "targets": targets,
        }))
    })
    .await?;
    transport::json_response(StatusCode::OK, value)
}

async fn get_preview(
    State(bound): State<SocketAddr>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    let scope = transport::authorize(&parts, peer, bound).await?;
    transport::json_optional::<Value>(body, 0).await?;
    let mut query = transport::query(parts.uri.query())?;
    let id = query.remove("id");
    let since = query.remove("since");
    let cwd = query.remove("cwd");
    let model = query.remove("model");
    let limit = match query.remove("limit") {
        None => 200,
        Some(raw) => raw
            .parse::<usize>()
            .ok()
            .filter(|v| (1..=2000).contains(v))
            .ok_or_else(invalid)?,
    };
    if !query.is_empty() {
        return Err(invalid());
    }
    rest_dispatch::submit(scope, Access::Read, |_| Ok(())).await?;
    let summary = tokio::task::spawn_blocking(move || {
        respire_app::session_import::scan_sessions(
            id.as_deref(),
            since.as_deref(),
            cwd.as_deref(),
            model.as_deref(),
            limit,
            None,
            false,
            false,
            |_| {},
        )
    })
    .await
    .map_err(|_| transport::unavailable())?
    .map_err(|_| invalid())?;
    let value = json!({
        "scanned": summary.scanned,
        "pending": summary.pending.len(),
        "skipped_imported": summary.skipped_imported,
        "deferred_by_limit": summary.deferred_by_limit,
        "by_platform": summary.by_platform.iter().map(|(pid, count)| json!({"id": pid, "count": count})).collect::<Vec<_>>(),
        "sessions": summary.pending.iter().map(|session| session.to_json()).collect::<Vec<_>>(),
    });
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

async fn post_apply(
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
    let req: ApplyRequest = transport::json_object(body, 64 * 1024).await?;
    if let Some(limit) = req.limit {
        if !(1..=2000).contains(&limit) {
            return Err(invalid());
        }
    }
    let limit = req.limit.unwrap_or(200);
    let keys = transport::session_keys(scope.clone()).await?;
    let auth_scope = scope.clone();
    let value = rest_dispatch::submit_publication(
        scope,
        move |store, admitted| {
            let selection = store.store.active_selection().map_err(write_failure)?;
            let bearer_revoked = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let revoked_flag = bearer_revoked.clone();
            respire_app::core_sdk::profiles::scoped(selection, move || -> anyhow::Result<Value> {
                let summary = respire_app::session_import::scan_sessions(
                    req.id.as_deref(),
                    req.since.as_deref(),
                    req.cwd.as_deref(),
                    req.model.as_deref(),
                    limit,
                    None,
                    false,
                    false,
                    |_| {},
                )
                .map_err(|e| respire_app::input_error::InputError(e.to_string()))?;
                if summary.no_installed_stores {
                    return Ok(json!({
                        "imported": 0,
                        "scanned": 0,
                        "skipped_imported": 0,
                        "deferred_by_limit": 0,
                        "no_installed_stores": true,
                        "by_platform": [],
                    }));
                }
                let by_platform: Vec<Value> = summary
                    .by_platform
                    .iter()
                    .map(|(pid, count)| json!({"id": pid, "count": count}))
                    .collect();
                let mut cursor = summary.cursor;
                let pending = summary.pending;
                let not_imported = pending.len() + summary.deferred_by_limit;
                let convert_options = respire_app::session_import::ConvertOptions {
                    kind: respire_app::Kind::Context,
                    importance: "trivial".to_owned(),
                    parent: String::new(),
                    user: respire_app::service::current_user(),
                    device: respire_app::service::device_tag(),
                    project: String::new(),
                };
                let mut entries: Vec<respire_app::MemoryEntry> = pending
                    .iter()
                    .map(|session| respire_app::session_import::session_entry(session, &convert_options))
                    .collect();
                if entries.is_empty() {
                    return Ok(json!({
                        "imported": 0,
                        "scanned": summary.scanned,
                        "skipped_imported": summary.skipped_imported,
                        "deferred_by_limit": not_imported,
                        "no_installed_stores": false,
                        "by_platform": by_platform,
                    }));
                }
                let outcome = respire_app::session_import::import_entries_into_store(
                    store.store,
                    &keys,
                    None::<&respire_app::core_sdk::search::HashingEmbedder>,
                    &mut entries,
                    "",
                    |_, _| {},
                    |start, completed| {
                        for (offset, ok) in completed.iter().enumerate() {
                            if *ok {
                                cursor.mark(&pending[start + offset]);
                            }
                        }
                        cursor.save()?;
                        Ok(())
                    },
                    || {
                        if !auth_scope.bearer_is_current() {
                            revoked_flag.store(true, std::sync::atomic::Ordering::Relaxed);
                            return false;
                        }
                        store.may_commit() && admitted.admit()
                    },
                    writes::notify,
                )?;
                let store_skipped = pending.len().saturating_sub(outcome.imported);
                Ok(json!({
                    "imported": outcome.imported,
                    "scanned": summary.scanned,
                    "skipped_imported": summary.skipped_imported + store_skipped,
                    "deferred_by_limit": not_imported - pending.len(),
                    "no_installed_stores": false,
                    "by_platform": by_platform,
                }))
            })
            .map_err(|err| {
                if bearer_revoked.load(std::sync::atomic::Ordering::Relaxed) {
                    transport::unauthorized()
                } else if err.is::<respire_app::input_error::InputError>() {
                    invalid()
                } else {
                    write_failure(err)
                }
            })
        },
        || {
            Problem::new(
                StatusCode::CONFLICT,
                "session_import_outcome_unknown",
                "Check imported sessions before retrying",
            )
        },
        true,
    )
    .await?;
    transport::json_response(StatusCode::OK, value)
}
