//! Read-only projections of the verified, already-open serving library.
use super::{
    registration::{bind, RouteSpec, Verb},
    rest_dispatch::{self, Access, LibraryContext},
    transport::{self, invalid, unavailable},
    Problem, V1Result,
};
use axum::{
    body::{self, Body},
    extract::{ConnectInfo, Request, State},
    http::{Method, StatusCode},
    response::Response,
    Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use respire_app::service;
use serde_json::{json, Value};
use std::net::SocketAddr;

#[path = "extended_reads.rs"]
mod extended;

#[derive(Clone, Copy)]
enum Read {
    Memory,
    Page,
    Light,
    Sync,
    ModelCatalog,
    ActiveAssets,
    Diary,
    OrganizeSuggestions,
    SpaceMembers,
}

pub(super) fn routes(bound: SocketAddr) -> Router {
    let mut router = extended::routes();
    for (path, operation, read) in [
        ("/v1/memories/{memoryId}", "getMemory", Read::Memory),
        ("/v1/memories", "listMemories", Read::Page),
        ("/v1/status/light", "getLightStatus", Read::Light),
        ("/v1/sync/status", "getSyncStatus", Read::Sync),
        ("/v1/models/catalog", "getModelCatalog", Read::ModelCatalog),
        (
            "/v1/models/active-assets",
            "getActiveModelAssets",
            Read::ActiveAssets,
        ),
        ("/v1/diary", "listDiaryEntries", Read::Diary),
        (
            "/v1/spaces/{spaceId}/members",
            "listSpaceMembers",
            Read::SpaceMembers,
        ),
        (
            "/v1/organize/suggestions",
            "getOrganizeSuggestions",
            Read::OrganizeSuggestions,
        ),
    ] {
        router = bind(
            router,
            RouteSpec::new(Verb::Get, path, operation),
            move |State(bound): State<SocketAddr>,
                  ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
                  request: Request<Body>| { handle(read, bound, peer, request) },
        );
    }
    bind(
        router,
        RouteSpec::new(Verb::Get, "/v1/host/account", "getHostAccount"),
        host_account,
    )
    .method_not_allowed_fallback(super::method_not_allowed)
    .with_state(bound)
}

async fn host_account(
    State(bound): State<SocketAddr>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request<Body>,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    if parts.method != Method::GET {
        return Err(super::method_not_allowed().await);
    }
    let bearer = transport::require_local_bearer(&parts, peer, bound).await?;
    if parts.uri.query().is_some() {
        return Err(invalid());
    }
    transport::json_optional::<Value>(body, 0).await?;
    let status = super::owner_control::bounded_blocking(move || {
        let status = crate::rpc_serve::v1_host_account_status().map_err(|_| unavailable())?;
        if !transport::bearer_is_current(&bearer) {
            return Err(transport::unauthorized());
        }
        Ok(status)
    })
    .await?;
    transport::json_response(StatusCode::OK, status)
}

async fn handle(
    read: Read,
    bound: SocketAddr,
    peer: SocketAddr,
    request: Request<Body>,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    if parts.method != Method::GET {
        return Err(super::method_not_allowed().await);
    }
    let scope = transport::authorize(&parts, peer, bound).await?;
    tokio::time::timeout(crate::network::IO_WAIT, body::to_bytes(body, 0))
        .await
        .map_err(|_| {
            Problem::new(
                StatusCode::REQUEST_TIMEOUT,
                "request_body_timeout",
                "Request body incomplete",
            )
        })?
        .map_err(|_| invalid())?;
    let mut query = transport::query(parts.uri.query())?;
    let space = matches!(
        read,
        Read::Page | Read::Light | Read::Diary | Read::OrganizeSuggestions
    )
    .then(|| query.remove("space_id"))
    .flatten();
    let call = match read {
        Read::Memory => {
            let raw = parts
                .uri
                .path()
                .strip_prefix("/v1/memories/")
                .ok_or_else(invalid)?;
            let review_session = query
                .remove("review_session")
                .or_else(|| {
                    parts
                        .headers
                        .get("x-respire-review-session")
                        .and_then(|value| value.to_str().ok())
                        .map(str::to_owned)
                })
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty());
            Call::Memory(transport::decode(raw, false)?, review_session)
        }
        Read::Page => {
            let limit = parse_limit(query.remove("limit"))?;
            let cursor = query
                .remove("cursor")
                .map(|raw| {
                    let bytes = URL_SAFE_NO_PAD.decode(raw).map_err(|_| invalid())?;
                    serde_json::from_slice(&bytes).map_err(|_| invalid())
                })
                .transpose()?;
            let filter = Filter::parse(&mut query)?;
            Call::Page(limit, cursor, filter)
        }
        Read::SpaceMembers => {
            let raw = parts
                .uri
                .path()
                .strip_prefix("/v1/spaces/")
                .and_then(|path| path.strip_suffix("/members"))
                .ok_or_else(invalid)?;
            Call::SpaceMembers(transport::decode(raw, false)?)
        }
        Read::Light => Call::Light,
        Read::Sync => Call::Sync,
        Read::ModelCatalog => Call::ModelCatalog,
        Read::ActiveAssets => Call::ActiveAssets,
        Read::OrganizeSuggestions => Call::OrganizeSuggestions(parse_limit(query.remove("top"))?),
        Read::Diary => Call::Diary(
            query
                .remove("date")
                .map(|date| super::diary::parse_date(&date).map(|_| date))
                .transpose()?,
        ),
    };
    if !query.is_empty() {
        return Err(invalid());
    }
    let value = rest_dispatch::submit(scope, Access::Read, move |ctx| call.run(ctx, space)).await?;
    transport::json_response(StatusCode::OK, value)
}

fn parse_limit(raw: Option<String>) -> V1Result<usize> {
    match raw {
        None => Ok(50),
        Some(raw) if raw.bytes().all(|byte| byte.is_ascii_digit()) => raw
            .parse::<usize>()
            .ok()
            .filter(|value| (1..=200).contains(value))
            .ok_or_else(invalid),
        Some(_) => Err(invalid()),
    }
}

enum Call {
    Memory(String, Option<String>),
    Page(usize, Option<(String, i64)>, Filter),
    Light,
    Sync,
    ModelCatalog,
    ActiveAssets,
    Diary(Option<String>),
    OrganizeSuggestions(usize),
    SpaceMembers(String),
}

#[derive(Default)]
struct Filter {
    kind: Option<respire_app::memory::Kind>,
    project: Option<String>,
    related: Option<String>,
}

impl Filter {
    fn parse(query: &mut std::collections::BTreeMap<String, String>) -> V1Result<Self> {
        let kind = query
            .remove("type")
            .map(|kind| respire_app::memory::Kind::try_from_str(&kind).ok_or_else(invalid))
            .transpose()?;
        Ok(Self {
            kind,
            project: query.remove("project"),
            related: query.remove("related"),
        })
    }

    fn matches(&self, entry: &respire_app::MemoryEntry) -> bool {
        self.kind.is_none_or(|kind| entry.kind == kind)
            && self
                .project
                .as_ref()
                .is_none_or(|project| entry.project == *project)
            && self.related.as_ref().is_none_or(|id| {
                entry.see_also.contains(id) || entry.supersedes == *id || entry.superseded_by == *id
            })
    }
}

pub(super) fn space_id(ctx: &LibraryContext<'_>) -> V1Result<String> {
    let path = &ctx.scope.canonical_profile;
    if service::main_data_dir()
        .canonicalize()
        .map_err(|_| unavailable())?
        == *path
    {
        return Ok("main".to_owned());
    }
    let root = service::accounts_root()
        .canonicalize()
        .map_err(|_| unavailable())?;
    path.file_name()
        .and_then(|name| name.to_str())
        .filter(|_| path.parent() == Some(root.as_path()))
        .map(str::to_owned)
        .ok_or_else(unavailable)
}

pub(super) fn check_space(ctx: &LibraryContext<'_>, requested: Option<String>) -> V1Result<()> {
    let selected = resolve_memory_space(ctx, requested)?;
    if is_device_local_space(selected.as_deref()) {
        return with_memory_store(ctx, selected, |_, _| {
            Err(Problem::new(
                StatusCode::CONFLICT,
                "space_operation_unavailable",
                "This operation is unavailable in a device-local space",
            ))
        });
    }
    check_requested_space(ctx, selected.as_deref())
}

fn check_requested_space(ctx: &LibraryContext<'_>, requested: Option<&str>) -> V1Result<()> {
    if let Some(requested) = requested {
        if requested != space_id(ctx)? {
            return Err(Problem::new(
                StatusCode::NOT_FOUND,
                "space_not_found",
                "Space not found",
            ));
        }
    }
    Ok(())
}

pub(super) fn is_device_local_space(space: Option<&str>) -> bool {
    space
        .and_then(|space| space.strip_prefix("local-"))
        .and_then(|id| uuid::Uuid::parse_str(id).ok().map(|uuid| (id, uuid)))
        .is_some_and(|(id, uuid)| uuid.get_version_num() == 4 && uuid.simple().to_string() == id)
}

pub(super) fn resolve_memory_space(
    ctx: &LibraryContext<'_>,
    requested: Option<String>,
) -> V1Result<Option<String>> {
    match requested {
        Some(id) => Ok(Some(id)),
        None => ctx
            .library
            .active_device_space(ctx.ownership)
            .map_err(|_| unavailable()),
    }
}

pub(super) fn with_memory_store<T>(
    ctx: &LibraryContext<'_>,
    requested: Option<String>,
    run: impl FnOnce(&respire_app::transport::local::LocalStore, bool) -> V1Result<T>,
) -> V1Result<T> {
    let requested = resolve_memory_space(ctx, requested)?;
    if let Some(id) = requested
        .as_deref()
        .filter(|id| is_device_local_space(Some(id)))
    {
        return ctx
            .library
            .with_device_space_store(
                ctx.ownership,
                id,
                || ctx.may_commit(),
                |store| run(store, true),
            )
            .map_err(|_| {
                if ctx.scope.bearer_is_current() {
                    unavailable()
                } else {
                    transport::unauthorized()
                }
            })?
            .ok_or_else(|| {
                Problem::new(StatusCode::NOT_FOUND, "space_not_found", "Space not found")
            })?;
    }
    check_requested_space(ctx, requested.as_deref())?;
    run(ctx.store, false)
}

fn memory_page(
    ctx: &LibraryContext<'_>,
    store: &respire_app::transport::local::LocalStore,
    limit: usize,
    mut after: Option<(String, i64)>,
    filter: Filter,
) -> V1Result<Value> {
    let mut items = Vec::new();
    loop {
        let rows = store
            .active_memory_page(201, after.as_ref().map(|(stamp, id)| (stamp.as_str(), *id)))
            .map_err(|_| unavailable())?;
        if rows.is_empty() {
            return Ok(json!({"items":items,"next_cursor":null}));
        }
        for (row_id, row) in rows {
            after = Some((row.updated_at.clone(), row_id));
            let entry = ctx
                .library
                .open_memory(&row)
                .map_err(super::writes::write_failure)?;
            if filter.matches(&entry) {
                items.push(super::writes::memory_fields::item(&entry)?);
            }
            if items.len() == limit {
                let next =
                    URL_SAFE_NO_PAD.encode(serde_json::to_vec(&after).map_err(|_| unavailable())?);
                return Ok(json!({"items":items,"next_cursor":next}));
            }
        }
    }
}

pub(super) fn item(entry: respire_app::MemoryEntry) -> Value {
    json!({"id":entry.id, "content":entry.content, "title":entry.title, "tags":entry.tags,
        "category":entry.kind.as_str(), "parent_id":(!entry.parent_id.is_empty()).then_some(entry.parent_id),
        "created_at":entry.created_at, "updated_at":entry.updated_at,
        "importance":entry.importance, "project":entry.project,
        "supersedes":entry.supersedes, "superseded_by":entry.superseded_by, "see_also":entry.see_also,
        "memory_contract":entry.metadata.memory_contract, "summary":entry.metadata.summary,
        "source_refs":entry.metadata.source_refs, "valid_until":entry.metadata.valid_until})
}

impl Call {
    fn run(self, ctx: &LibraryContext<'_>, requested: Option<String>) -> V1Result<Value> {
        if !matches!(
            self,
            Self::Memory(..)
                | Self::Page(..)
                | Self::Light
                | Self::Sync
                | Self::Diary(..)
                | Self::OrganizeSuggestions(..)
        ) {
            check_requested_space(ctx, requested.as_deref())?;
        }
        match self {
            Self::Page(limit, after, filter) => with_memory_store(ctx, requested, |store, _| {
                memory_page(ctx, store, limit, after, filter)
            }),
            Self::Memory(id, review_session) => with_memory_store(ctx, None, |store, _| {
                let row = store
                    .active_memory_exact(&id)
                    .map_err(|_| unavailable())?
                    .ok_or_else(super::writes::missing_memory)?;
                let entry = ctx
                    .library
                    .open_memory(&row)
                    .map_err(super::writes::write_failure)?;
                if let Some(session) = review_session.as_deref() {
                    let revision = super::writes::memory_review_gate::memory_revision_token(&row);
                    let lib_key = super::writes::memory_review_gate::library_key(
                        store,
                        &ctx.scope.account,
                    )
                    .map_err(super::writes::write_failure)?;
                    super::writes::memory_review_gate::record_read_evidence(
                        session,
                        &lib_key,
                        &entry.id,
                        &revision,
                    );
                }
                super::writes::memory_fields::item(&entry)
            }),
            Self::Light => {
                let selected = resolve_memory_space(ctx, requested)?;
                let id = match &selected {
                    Some(id) => id.clone(),
                    None => space_id(ctx)?,
                };
                with_memory_store(ctx, selected, |store, _| {
                    let generation = store.active_generation_key().map_err(|_| unavailable())?;
                    let (local_total, _) = store.catalog_counts().map_err(|_| unavailable())?;
                    let (total, diaries, indexed, updated) = store
                        .light_status_counts(&generation)
                        .map_err(|_| unavailable())?;
                    Ok(
                        json!({"space_id": id, "memory_count": total, "local_total": local_total,
                        "diary_count": diaries, "indexed_count": indexed, "last_updated_at": updated,
                        "retrieval_index": crate::rpc_worker::index_status(),
                        "model_operation": crate::model_progress::status().map_err(|_| unavailable())?}),
                    )
                })
            }
            Self::Sync => {
                let selected = resolve_memory_space(ctx, None)?;
                let id = match &selected {
                    Some(id) => id.clone(),
                    None => space_id(ctx)?,
                };
                with_memory_store(ctx, selected, |store, device_local| {
                    let (pending, _, _) = store.sync_counts().map_err(|_| unavailable())?;
                    let live = crate::sync_flow::sync_live();
                    let remote_configured = respire_app::sync::remote_configured();
                    let offline = device_local || !remote_configured;
                    let state = if offline {
                        "offline"
                    } else if crate::rpc_serve::SYNC_RUNNING.load(std::sync::atomic::Ordering::Acquire)
                    {
                        "syncing"
                    } else if live.phase == "err" {
                        "error"
                    } else {
                        "idle"
                    };
                    let (conflicts, remote_alive, pulled, pushed, sync_error) = if offline {
                        (0, 0, 0, 0, "")
                    } else {
                        (live.conflicts, live.remote_alive, live.pulled, live.pushed, live.error.as_str())
                    };
                    Ok(json!({"space_id":id, "state":state, "pending_outbox":pending,
                        "conflicts":conflicts, "remote_alive":remote_alive,
                        "pulled":pulled, "pushed":pushed, "error":sync_error,
                        "remote_configured":remote_configured,
                        "autosync":respire_app::service::autosync_enabled(),
                        "server_addr":respire_app::service::server_addr(),
                        "sync_scheduler":crate::rpc_serve::sync_scheduler_status()}))
                })
            }
            Self::SpaceMembers(id) => {
                check_space(ctx, Some(id))?;
                respire_app::login_transaction::owned_members(
                    &ctx.scope.canonical_profile,
                    ctx.ownership,
                    &ctx.scope.account,
                )
                .map_err(|_| unavailable())
            }
            Self::ModelCatalog => super::models::catalog(ctx.store)
                .and_then(|catalog| Ok(serde_json::to_value(catalog)?))
                .map_err(|_| unavailable()),
            Self::ActiveAssets => super::models::active_assets(ctx.store),
            Self::OrganizeSuggestions(top) => with_memory_store(ctx, requested, |store, _| {
                let suggestions = service::deepen_suggestions(store, &ctx.scope.account, top)
                    .map_err(|_| unavailable())?
                    .into_iter()
                    .map(|(id, children)| json!({
                        "kind": "deepen",
                        "target_id": id,
                        "summary": format!("Consider grouping the {children} direct children of this root."),
                    }))
                    .collect::<Vec<_>>();
                Ok(json!({"suggestions": suggestions}))
            }),
            Self::Diary(date) => with_memory_store(ctx, requested, |store, _| {
                let entries = ctx
                    .library
                    .diary_entries(store, date.as_deref(), crate::util::local_day_of)
                    .map_err(|_| unavailable())?
                    .into_iter()
                    .map(super::diary::item)
                    .collect::<Vec<_>>();
                Ok(json!({"entries": entries}))
            }),
        }
    }
}
