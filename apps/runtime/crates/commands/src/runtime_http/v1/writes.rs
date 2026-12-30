//! Protected writes on the serving dispatcher's active library.
use super::{
    registration::{bind, RouteSpec, Verb},
    rest_dispatch::{self, Admission, LibraryContext},
    transport, Problem, V1Result,
};
use axum::{
    body::Body,
    extract::{ConnectInfo, Request, State},
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
    Router,
};
use respire_app::{memory::Kind, service, MemoryEntry};
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;

#[path = "memory_business.rs"]
mod memory_business;
#[path = "memory_diary.rs"]
mod memory_diary;
#[path = "memory_fields.rs"]
pub(super) mod memory_fields;
#[path = "memory_intent.rs"]
pub(super) mod memory_intent;
#[path = "memory_review_gate.rs"]
pub(super) mod memory_review_gate;

#[cfg(test)]
#[path = "writes/create_test_admission.rs"]
pub(super) mod create_test_admission;

pub(super) fn routes(bound: SocketAddr) -> Router {
    let router = memory_business::routes();
    let router = bind(
        router,
        RouteSpec::new(
            Verb::Post,
            "/v1/host/transactions/login",
            "executeLoginTransaction",
        ),
        login,
    );
    let router = bind(
        router,
        RouteSpec::new(
            Verb::Post,
            "/v1/spaces/{spaceId}/members",
            "inviteSpaceMember",
        ),
        invite,
    );
    let router = bind(
        router,
        RouteSpec::new(Verb::Post, "/v1/memories", "createMemory"),
        create,
    );
    let router = bind(
        router,
        RouteSpec::new(Verb::Patch, "/v1/memories/{memoryId}", "updateMemory"),
        update,
    );
    bind(
        router,
        RouteSpec::new(Verb::Delete, "/v1/memories/{memoryId}", "deleteMemory"),
        delete,
    )
    // The GET router supplies the fallback for this shared path.
    .with_state(bound)
}

async fn delete(
    State(bound): State<SocketAddr>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request<Body>,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    if parts.method != Method::DELETE {
        return Err(super::method_not_allowed().await);
    }
    let scope = transport::authorize(&parts, peer, bound).await?;
    if parts.uri.query().is_some() {
        return Err(transport::invalid());
    }
    transport::json_optional::<serde_json::Value>(body, 0).await?;
    let id = memory_id(parts.uri.path())?;
    rest_dispatch::submit_memory_write(scope, move |ctx, admission| {
        super::reads::with_memory_store(ctx, None, |store, device_local| {
            if respire_app::service::off_mode() {
                return Err(Problem::new(
                    StatusCode::FORBIDDEN,
                    "memory_off",
                    "Memory service disabled",
                ));
            }
            if store
                .active_memory_exact(&id)
                .map_err(|_| transport::unavailable())?
                .is_none()
            {
                return Err(missing_memory());
            }
            if !admit_device_write(ctx, admission) {
                return Err(if ctx.scope.bearer_is_current() {
                    transport::unavailable()
                } else {
                    transport::unauthorized()
                });
            }
            if !store
                .forget_memory_exact(&id)
                .map_err(|_| transport::unavailable())?
            {
                return Err(missing_memory());
            }
            if !device_local {
                notify();
            }
            Ok(())
        })
    })
    .await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

#[derive(Deserialize, Serialize)]
pub(super) struct Create {
    pub space_id: Option<String>,
    pub title: Option<String>,
    pub content: String,
    pub parent_id: Option<String>,
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_root: Option<bool>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(flatten)]
    pub fields: memory_fields::Fields,
    #[serde(flatten)]
    pub intent: memory_intent::Intent,
}

#[derive(Deserialize, Serialize)]
struct Update {
    title: Option<String>,
    content: Option<String>,
    tags: Option<Vec<String>>,
    parent_id: Option<String>,
    category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expected_revision: Option<String>,
    #[serde(flatten)]
    fields: memory_fields::Fields,
    #[serde(flatten)]
    intent: memory_intent::Intent,
}

async fn create(
    State(bound): State<SocketAddr>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request<Body>,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    let scope = transport::authorize(&parts, peer, bound).await?;
    if parts.uri.query().is_some() {
        return Err(transport::invalid());
    }
    let dedup_gate = parts
        .headers
        .get("x-respire-dedup-gate")
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        == Some("1");
    let input = transport::json::<Create>(body, super::super::MAX_BODY as usize).await?;
    validate_fields(Some(&input.content), &input.tags)?;
    let kind = match input.category.as_deref() {
        Some(category) => Kind::try_from_str(category).ok_or_else(transport::invalid)?,
        None => Kind::Context,
    };
    let intent = memory_intent::WriteIntent::new(
        &input.intent,
        "create",
        serde_json::to_value(&input).map_err(|_| transport::invalid())?,
    )?;
    let keys = transport::session_keys(scope.clone()).await?;
    let entry = rest_dispatch::submit_memory_create(scope, move |ctx, admission| {
        memory_fields::check_scope(
            ctx,
            input.space_id.clone(),
            input.intent.expected_scope.as_ref(),
        )?;
        super::reads::with_memory_store(ctx, input.space_id, |store, device_local| {
            if let Some(receipt) = intent.replay(store)? {
                return memory_business::replay(ctx, admission, receipt);
            }
            let explicit_title = input
                .title
                .as_deref()
                .is_some_and(|title| !title.trim().is_empty());
            let title = input
                .title
                .filter(|title| !title.trim().is_empty())
                .unwrap_or_else(|| service::derive_title(&input.content));
            let mut entry = new_entry(ctx.scope.account.clone(), title, input.content);
            entry.parent_id = input.parent_id.unwrap_or_default();
            entry.kind = kind;
            entry.tags = input.tags;
            let has_metadata_patch = input.fields.metadata_patch()?.is_some();
            input.fields.apply(&mut entry)?;
            let expected_snapshot = if dedup_gate {
                Some(memory_review_gate::enforce_create_dedup_gate(
                    store,
                    &keys,
                    &ctx.scope.account,
                    &entry,
                    has_metadata_patch,
                    input.review_token.as_deref(),
                    input.allow_root,
                )?)
            } else {
                None
            };
            let expected_snapshot = expected_snapshot.flatten();
            if entry.kind == Kind::Skill && entry.importance == "important" {
                let missing = crate::skill::missing_sections(&entry.content);
                if !missing.is_empty() {
                    eprintln!(
                        "WARN skill template missing {} - add {} (see `rsrs audit`)",
                        missing.join("/"),
                        crate::skill::SECTIONS.join("/")
                    );
                }
            }
            let diary_plan = memory_diary::prepare_create_diary(
                store,
                &keys,
                &ctx.scope.account,
                explicit_title,
                has_metadata_patch,
                &mut entry,
                chrono::Local::now(),
            )
            .map_err(write_failure)?;
            memory_fields::validate_links(ctx, store, &entry)?;
            let item = memory_fields::item(&entry)?;
            let hook_events = crate::hooks::EventScope::begin();
            store
                .write_transaction(|| {
                    if let Some(expected) = expected_snapshot.as_ref() {
                        let current_rev = store.retrieval_revision()?;
                        let current_model = store.retrieval_model()?;
                        let current_settings_hash =
                            memory_business::current_query_settings_hash(store, &entry.content)?;
                        if current_rev != expected.retrieval_revision
                            || current_model != expected.model
                            || current_settings_hash != expected.query_settings_hash
                        {
                            return Err(Problem::new(
                                StatusCode::CONFLICT,
                                "candidate_set_stale",
                                "Candidate snapshot changed before commit; restart candidate lookup.",
                            )
                            .into());
                        }
                    }
                    if !entry.parent_id.trim().is_empty()
                        && store.active_memory_exact(&entry.parent_id)?.is_none()
                    {
                        return Err(missing_memory().into());
                    }
                    memory_fields::commit_diary(
                        &keys,
                        store,
                        &entry,
                        diary_plan.previous.as_deref(),
                        &diary_plan.duplicates,
                        || {
                            #[cfg(test)]
                            create_test_admission::wait();
                            ctx.may_commit() && admission.admit()
                        },
                    )?;
                    intent.save(store, &item)?;
                    Ok(())
                })
                .map_err(|error| {
                    if ctx.scope.bearer_is_current() {
                        write_failure(error)
                    } else {
                        transport::unauthorized()
                    }
                })?;
            crate::hooks::record(
                crate::hooks::HookEvent::PostRemember,
                crate::hooks::remember_done_payload(&entry.id, &entry.title, &entry.importance),
            );
            let recorded_events = hook_events.finish();
            if !device_local {
                crate::rpc_worker::kick_index_after_create();
                service::notify_autosync();
            }
            let mut item = item;
            item["operation_id"] = serde_json::json!(intent.id);
            item["host_plugin_events"] = serde_json::json!(recorded_events);
            Ok(item)
        })
    })
    .await?;

    transport::json_response(StatusCode::CREATED, entry)
}

async fn update(
    State(bound): State<SocketAddr>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request<Body>,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    let scope = transport::authorize(&parts, peer, bound).await?;
    if parts.uri.query().is_some() {
        return Err(transport::invalid());
    }
    let dedup_gate = parts
        .headers
        .get("x-respire-dedup-gate")
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        == Some("1");
    let id = memory_id(parts.uri.path())?;
    let input = transport::json::<Update>(body, super::super::MAX_BODY as usize).await?;
    if parts.uri.path().ends_with("/retitle") && (input.title.as_ref().is_none_or(|title| title.trim().is_empty())
        || input.content.is_some() || input.tags.is_some() || input.parent_id.is_some()
        || input.category.is_some() || !input.fields.is_empty()) { return Err(transport::invalid()); }
    let intent = memory_intent::WriteIntent::new(
        &input.intent,
        &format!("update:{id}"),
        serde_json::to_value(&input).map_err(|_| transport::invalid())?,
    )?;
    let keys = transport::session_keys(scope.clone()).await?;
    validate_fields(
        input.content.as_deref(),
        input.tags.as_deref().unwrap_or_default(),
    )?;
    let entry = rest_dispatch::submit_memory_write(scope, move |ctx, admission| {
        memory_fields::check_scope(ctx, None, input.intent.expected_scope.as_ref())?;
        super::reads::with_memory_store(ctx, None, |store, device_local| {
            if let Some(receipt) = intent.replay(store)? {
                return memory_business::replay(ctx, admission, receipt);
            }
            let previous = store.active_memory_exact(&id).map_err(write_failure)?.ok_or_else(missing_memory)?;
            let mut current = ctx.library.open_memory(&previous).map_err(write_failure)?;
            if dedup_gate
                && input
                    .expected_revision
                    .as_deref()
                    .is_none_or(|rev| rev.trim().is_empty())
            {
                return Err(Problem::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "revision_required",
                    "PATCH with X-Respire-Dedup-Gate: 1 requires expected_revision.",
                ));
            }
            if input.title.is_none()
                && input.content.is_none()
                && input.tags.is_none()
                && input.parent_id.is_none()
                && input.category.is_none()
                && input.fields.is_empty()
            {
                return memory_fields::item(&current);
            }
            if let Some(title) = &input.title {
                current.title = title.clone();
            }
            if let Some(content) = &input.content {
                current.content = content.clone();
            }
            if let Some(tags) = &input.tags {
                current.tags = tags.clone();
            }
            if let Some(parent) = &input.parent_id {
                current.parent_id = parent.clone();
            }
            if let Some(category) = &input.category {
                current.kind = Kind::try_from_str(category).ok_or_else(transport::invalid)?;
            }
            input.fields.apply(&mut current)?;
            memory_fields::validate_links(ctx, store, &current)?;
            let item = store
                .write_transaction(|| {
                    if let Some(expected_rev) = input.expected_revision.as_deref() {
                        let current_row = store
                            .active_memory_exact(&id)?
                            .ok_or_else(missing_memory)?;
                        let current_opened = ctx.library.open_memory(&current_row)?;
                        anyhow::ensure!(
                            memory_review_gate::entry_record_revision(&current_opened, &current_row)
                                == expected_rev,
                            respire_app::transport::local::MemorySourceChanged
                        );
                    }
                    let mut entry = current;
                    entry.updated_at = store.edit_stamp(&id)?;
                    entry.modified_by = service::device_tag();
                    memory_fields::commit(
                        &keys,
                        store,
                        &entry,
                        Some(&previous.ciphertext),
                        || admit_device_write(ctx, admission),
                    )?;
                    let item = memory_fields::item(&entry)?;
                    intent.save(store, &item)?;
                    Ok(item)
                })
                .map_err(write_failure)?;
            if !device_local {
                notify();
            }
            let mut item = item;
            item["operation_id"] = serde_json::json!(intent.id);
            Ok(item)
        })
    })
    .await?;
    transport::json_response(StatusCode::OK, entry)
}

pub(super) fn admit_device_write(ctx: &LibraryContext<'_>, admission: &Admission) -> bool {
    ctx.may_commit() && admission.admit()
}

pub(super) fn validate_fields(content: Option<&str>, tags: &[String]) -> V1Result<()> {
    if content.is_some_and(|text| text.trim().is_empty())
        || tags
            .iter()
            .any(|tag| tag.trim() != tag || tag.is_empty() || tag.contains(','))
    {
        return Err(transport::invalid());
    }
    Ok(())
}

fn memory_id(path: &str) -> V1Result<String> {
    let path = path.strip_suffix("/retitle").unwrap_or(path);
    let id = transport::decode(
        path.strip_prefix("/v1/memories/")
            .ok_or_else(transport::invalid)?,
        false,
    )?;
    if id.is_empty() {
        return Err(transport::invalid());
    }
    Ok(id)
}

pub(super) fn missing_memory() -> Problem {
    Problem::new(
        StatusCode::NOT_FOUND,
        "memory_not_found",
        "Memory not found",
    )
}

pub(super) fn write_failure(error: anyhow::Error) -> Problem {
    let error = match error.downcast::<Problem>() {
        Ok(problem) => return problem,
        Err(error) => error,
    };
    use respire_app::metadata_gate::WriteError;
    if matches!(error.downcast_ref::<WriteError>(), Some(WriteError::Disabled)) {
        return Problem::new(
            StatusCode::CONFLICT,
            "memory_metadata_v1_disabled",
            "Enable the memory metadata contract before writing extended metadata",
        );
    }
    if error.is::<respire_app::memory::model::metadata::MetadataError>()
        || matches!(error.downcast_ref::<WriteError>(), Some(WriteError::InvalidMetadata(_)))
    {
        return Problem::new(
            StatusCode::BAD_REQUEST,
            "invalid_metadata",
            "Invalid memory metadata",
        );
    }
    if error.is::<respire_app::transport::local::MemorySourceChanged>() {
        return Problem::new(
            StatusCode::CONFLICT,
            "memory_changed",
            "Memory changed during update",
        );
    }
    if error.downcast_ref::<service::IndexPending>().is_some() {
        return Problem::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "index_pending",
            "Index is still building for candidate scoring; retry shortly.",
        );
    }
    transport::unavailable()
}

pub(super) fn notify() {
    service::notify_index();
    service::notify_autosync();
}

pub(super) fn new_entry(user: String, title: String, content: String) -> MemoryEntry {
    let stamp = crate::util::now_stamp();
    let device = service::device_tag();
    MemoryEntry {
        id: uuid::Uuid::new_v4().to_string(),
        title,
        content,
        user,
        parent_id: String::new(),
        kind: Kind::Context,
        tags: Vec::new(),
        computer: device.clone(),
        device: device.clone(),
        modified_by: device,
        created_at: stamp.clone(),
        updated_at: stamp,
        emotion: -1.0,
        importance: "important".to_owned(),
        project: String::new(),
        supersedes: String::new(),
        superseded_by: String::new(),
        see_also: Vec::new(),
        metadata: Default::default(),
        unknown_fields: Default::default(),
    }
}

async fn invite(
    State(bound): State<SocketAddr>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request<Body>,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    let scope = transport::authorize(&parts, peer, bound).await?;
    if parts.uri.query().is_some() { return Err(transport::invalid()); }
    let path = parts.uri.path().strip_prefix("/v1/spaces/")
        .and_then(|p| p.strip_suffix("/members")).ok_or_else(transport::invalid)?;
    let id = transport::decode(path, false)?;
    let input: respire_app::login_transaction::SpaceInviteRequest = transport::json(body, 2048).await?;
    input.clone().into_host_operation().map_err(|_| transport::invalid())?;
    let member = rest_dispatch::submit_publication(scope, move |ctx, admission| {
        if super::reads::is_device_local_space(Some(&id)) {
            return Err(Problem::new(StatusCode::CONFLICT, "space_offline", "An online space is required"));
        }
        super::reads::check_space(ctx, Some(id))?;
        respire_app::login_transaction::pending_invite(&ctx.scope.canonical_profile, ctx.ownership,
            ctx.library.cloud_account().map_err(|_| transport::unavailable())?, input, || ctx.may_commit() && admission.admit())
            .map_err(|err| if err.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied) {
                Problem::new(StatusCode::FORBIDDEN, "space_owner_required", "Space owner required")
            } else { transport::unavailable() })?.ok_or_else(|| Problem::new(StatusCode::CONFLICT,
                "space_offline", "An online space is required"))
    }, || Problem::new(StatusCode::CONFLICT, "invite_outcome_unknown", "Check space membership"), false).await?;
    transport::json_response(StatusCode::CREATED, member)
}

async fn login(State(bound): State<SocketAddr>, ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request<Body>) -> V1Result<Response> {
    use respire_app::login_transaction::{request_login, LoginAdmission};
    let (parts, body) = request.into_parts();
    super::owner_request::admit_loopback_only(&parts, peer, bound)?;
    let scope = transport::authorize(&parts, peer, bound).await?;
    if parts.uri.query().is_some() { return Err(transport::invalid()); }
    let intent = transport::json(body, 1024).await?;
    let result = rest_dispatch::submit_publication(scope, move |ctx, admission| {
        request_login(&ctx.scope.canonical_profile, ctx.library.cloud_account().map_err(|_| transport::unavailable())?, ctx.ownership, intent,
            || ctx.may_commit() && admission.admit())
            .map_err(|_| transport::unavailable())
    }, || Problem::new(StatusCode::CONFLICT, "login_request_unconfirmed", "Check the current host account state"), true).await?;
    match result {
        LoginAdmission::Pending => transport::json_response(StatusCode::OK, serde_json::json!({"status":"pending_confirmation"})),
        LoginAdmission::Conflict => Err(Problem::new(StatusCode::CONFLICT,"transaction_pending","Another account transaction is pending")),
        LoginAdmission::RequiresEmptyProfile => Err(Problem::new(StatusCode::CONFLICT,"profile_not_empty","Offline key generation requires an empty profile")),
    }
}
