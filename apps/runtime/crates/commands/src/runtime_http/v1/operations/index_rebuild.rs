//! Additive /v1/index/rebuild asynchronous operation endpoint.
use super::{
    super::{
        reads,
        registration::{bind, RouteSpec, Verb},
        rest_dispatch,
        transport::{self, invalid, unauthorized, unavailable},
        writes::write_failure,
        Problem, V1Result,
    },
    state::{self, Phase},
};
use axum::{
    body::{self, Body},
    extract::{ConnectInfo, Request, State},
    http::{header::CONTENT_TYPE, HeaderMap, StatusCode},
    response::Response,
    Router,
};
use respire_app::{memory::search::Embedder, transport::local::LocalStore};
use serde_json::Value;
use std::{
    net::SocketAddr,
    sync::atomic::{AtomicBool, Ordering},
};
use uuid::Uuid;

static REBUILD_ACTIVE: AtomicBool = AtomicBool::new(false);

struct RebuildLease;

impl RebuildLease {
    fn try_acquire() -> Option<Self> {
        REBUILD_ACTIVE
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| Self)
    }
}

impl Drop for RebuildLease {
    fn drop(&mut self) {
        REBUILD_ACTIVE.store(false, Ordering::Release);
    }
}

pub(in crate::runtime_http::v1) fn routes(bound: SocketAddr) -> Router {
    bind(
        Router::new(),
        RouteSpec::new(Verb::Post, "/v1/index/rebuild", "rebuildIndex"),
        rebuild,
    )
    .with_state(bound)
}

async fn parse_rebuild_body(headers: &HeaderMap, body: Body) -> V1Result<()> {
    let bytes = body::to_bytes(body, 32 * 1024)
        .await
        .map_err(|_| invalid())?;
    if bytes.is_empty() {
        return Ok(());
    }
    let is_json = headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .is_some_and(|media| media.trim().eq_ignore_ascii_case("application/json"));
    if !is_json {
        return Err(Problem::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported_media",
            "Send application/json.",
        ));
    }
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    if value.as_object().is_some_and(|map| map.is_empty()) {
        Ok(())
    } else {
        Err(invalid())
    }
}

fn busy() -> Problem {
    Problem::new(
        StatusCode::CONFLICT,
        "operation_in_progress",
        "Another model operation is running",
    )
}

fn rebuild_unknown() -> Problem {
    Problem::new(
        StatusCode::CONFLICT,
        "index_rebuild_outcome_unknown",
        "Index rebuild admission outcome is unknown; inspect active operations before retrying",
    )
}

fn progress_percent(done: usize, total: usize) -> u8 {
    if total == 0 {
        0
    } else {
        ((done * 100) / total).min(99) as u8
    }
}

fn prepare_rebuild_admission<T>(
    scope: &transport::RestScope,
    may_commit: bool,
    admission: &rest_dispatch::Admission,
    prepare_store: impl FnOnce() -> V1Result<T>,
) -> V1Result<(T, RebuildLease, crate::model_progress::Operation, state::Job, Response)> {
    let lease = RebuildLease::try_acquire().ok_or_else(busy)?;
    let operation_id = Uuid::new_v4();
    let Some(operation) =
        crate::model_progress::Operation::try_reserve_background_index(operation_id.to_string())
            .map_err(|_| unavailable())?
    else {
        return Err(busy());
    };
    let prepared = prepare_store()?;
    let job = state::registry().begin_with_id(operation_id, scope.clone(), "index_rebuild")?;
    let receipt = transport::json_response(StatusCode::ACCEPTED, job.accepted()?)?;
    if !may_commit || !admission.admit() {
        drop(operation);
        job.finish(Phase::Cancelled);
        return Err(unavailable());
    }
    Ok((prepared, lease, operation, job, receipt))
}

async fn rebuild(
    State(bound): State<SocketAddr>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    let scope = transport::authorize(&parts, peer, bound).await?;
    if parts.uri.query().is_some() {
        return Err(invalid());
    }
    parse_rebuild_body(&parts.headers, body).await?;
    let runtime = tokio::runtime::Handle::current();
    rest_dispatch::submit_publication(scope, move |ctx, admission| {
        let ((db_path, model, selection, device_target, vault), lease, operation, job, receipt) =
            prepare_rebuild_admission(&ctx.scope, ctx.may_commit(), &admission, || {
                let active_device_space = reads::resolve_memory_space(ctx, None)?
                    .filter(|id| reads::is_device_local_space(Some(id)));
                let device_target = active_device_space
                    .as_deref()
                    .map(|id| {
                        ctx.library
                            .device_space_target(ctx.ownership, id)
                            .map_err(|_| unavailable())
                    })
                    .transpose()?;
                reads::with_memory_store(ctx, active_device_space, |store, _| {
                    let db_path = store.database_path().ok_or_else(unavailable)?;
                    let model = store.retrieval_model().map_err(|_| unavailable())?;
                    let selection = store.active_selection().map_err(|_| unavailable())?;
                    Ok((
                        db_path,
                        model,
                        selection,
                        device_target,
                        ctx.library.model_switch_vault(),
                    ))
                })
            })?;
        let owner_scope = ctx.scope.clone();
        runtime.spawn_blocking(move || {
            let _lease = lease;
            let _operation = operation;
            _operation.enter_thread();
            if !job.start().unwrap_or(false) {
                return;
            }
            if transport::with_scope(&owner_scope, || Ok(())).is_err() {
                job.fail_problem(&unauthorized());
                return;
            }
            let entry = job.entry();
            let is_device_local = device_target.is_some();
            let run_rebuild = |store: &LocalStore| -> anyhow::Result<(usize, usize)> {
                transport::with_scope(&owner_scope, || Ok(()))
                    .map_err(|_| anyhow::anyhow!("authorization revoked"))?;
                let embedder = respire_app::memory::bge::BgeEmbedder::load_model(&model)?;
                let reembedded =
                    vault.rebuild_index_with_progress(store, &embedder, &model, |done, total| {
                        if entry.cancelled().unwrap_or(true) {
                            anyhow::bail!(crate::model_progress::OperationStopped::Cancelled);
                        }
                        transport::with_scope(&owner_scope, || Ok(()))
                            .map_err(|_| anyhow::anyhow!("authorization revoked"))?;
                        crate::model_progress::update(
                            "index",
                            &model,
                            done as u64,
                            Some(total as u64),
                        )?;
                        let _ = entry.progress_status(
                            progress_percent(done, total),
                            "index",
                            Some(done as u64),
                            Some(total as u64),
                            None,
                        );
                        Ok(())
                    })?;
                let dims = embedder.dims();
                let mut inner: anyhow::Result<()> = Ok(());
                transport::with_scope(&owner_scope, || {
                    inner = job.commit(true, || {
                        crate::model_progress::commit_final(|| {
                            store.meta_set("retrieval_model", &model)?;
                            if !is_device_local {
                                respire_app::diary::request_deep_repair();
                                crate::rpc_worker::kick_index();
                            }
                            Ok(())
                        })
                    });
                    Ok(())
                })
                .map_err(|_| anyhow::anyhow!("authorization revoked"))?;
                inner?;
                Ok((reembedded, dims))
            };
            let result = respire_app::core_sdk::profiles::scoped(selection, || {
                if let Some(target) = &device_target {
                    vault
                        .with_device_space_store(
                            target,
                            || transport::with_scope(&owner_scope, || Ok(())).is_ok(),
                            run_rebuild,
                        )?
                        .ok_or_else(|| anyhow::anyhow!("device space unavailable"))?
                } else {
                    respire_app::core_sdk::with_index_root(None, || {
                        let store = LocalStore::open_existing(&db_path)?;
                        run_rebuild(&store)
                    })
                }
            });
            match result {
                Ok((reembedded, dims)) => {
                    job.complete_with_result(serde_json::json!({
                        "reembedded": reembedded,
                        "dims": dims,
                    }));
                }
                Err(err)
                    if err.is::<crate::model_progress::OperationStopped>()
                        || entry.cancelled().unwrap_or(false) =>
                {
                    job.finish(Phase::Cancelled);
                }
                Err(err) => {
                    let problem = if transport::with_scope(&owner_scope, || Ok(())).is_err() {
                        unauthorized()
                    } else {
                        write_failure(err)
                    };
                    job.fail_problem(&problem);
                }
            }
        });
        Ok(receipt)
    }, rebuild_unknown, false)
    .await
}

#[cfg(test)]
#[path = "index_rebuild_tests.rs"]
mod tests;
