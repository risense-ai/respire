use super::{
    super::{
        reads,
        rest_dispatch::{self, Access, LibraryContext},
        transport, Problem, V1Result,
    },
    state::{self, Job, Phase},
};
use anyhow::Result;
use axum::{http::StatusCode, response::Response};
use respire_app::{
    sync::{self, SyncAccess, SyncLocal},
    login_transaction::local_binding::{InitialPull, ScopeChanged, Selection, Worker},
};
use serde::Deserialize;

#[cfg(test)]
#[path = "sync_child_tests.rs"]
mod child_tests;

#[derive(Deserialize)]
pub(super) struct Trigger {
    space_id: Option<String>,
    bind_account_id: Option<String>,
}

fn selected<T>(ctx: &LibraryContext<'_>, action: impl FnOnce(&Selection<'_>) -> Result<T>) -> Result<T> {
    use sha2::{Digest, Sha256};
    let publication = respire_protocol::runtime::RuntimeRequestScope {
        account_id: hex::encode(Sha256::digest(ctx.scope.account.as_bytes())),
        instance_id: ctx.scope.instance.to_string(),
        generation: ctx.scope.generation,
    };
    ctx.library.with_selected_local_store(ctx.ownership, ctx.store, |store, scope| {
        action(&Selection { ownership: ctx.ownership, store, selected: scope, published: &publication })
    })
}

enum Admission {
    Bound(Worker, i64),
    Bind(InitialPull),
}

pub(super) async fn enqueue(
    scope: transport::RestScope,
    request: Option<Trigger>,
) -> V1Result<Response> {
    rest_dispatch::submit(scope, Access::Write, move |ctx| {
        let bind = request.as_ref().and_then(|r| r.bind_account_id.as_deref());
        let requested = request.as_ref().and_then(|r| r.space_id.as_deref());
        check_mode()?;
        let admission = selected(ctx, |selection| {
            if requested.is_none() && selection.selected.space != "parent" {
                return Ok(Err(Problem::new(StatusCode::CONFLICT, "space_operation_unavailable",
                    "This operation requires an explicit active space")));
            }
            let expected = if selection.selected.space == "parent" {
                reads::space_id(ctx).map_err(|_| anyhow::anyhow!("parent space unavailable"))?
            } else {
                selection.selected.space.clone()
            };
            if selection.selected.space == "parent" && requested.is_some_and(|id| id != expected) {
                return Ok(Err(Problem::new(StatusCode::NOT_FOUND, "space_not_found", "Space not found")));
            }
            anyhow::ensure!(
                requested == Some(expected.as_str())
                    || (requested.is_none() && selection.selected.space == "parent"),
                "explicit active space required"
            );
            if let Some(account) = bind {
                anyhow::ensure!(ctx.scope.is_local(), "local confirmation required");
                if let Some(pull) = selection.begin_binding(account)? {
                    return Ok(Ok(Admission::Bind(pull)));
                }
            }
            Ok(Ok(Admission::Bound(selection.admit_worker()?, selection.store.outgoing_boundary()?)))
        }).map_err(|_| Problem::new(StatusCode::CONFLICT, "sync_unconfigured", "Remote sync is unavailable"))??;
        let job = state::registry().begin(ctx.scope.clone(), "sync")?;
        let receipt = transport::json_response(StatusCode::ACCEPTED, job.accepted()?)?;
        crate::rpc_serve::enqueue_v1_sync(PendingSync {
            job,
            admission,
            generation: crate::rpc_worker::sync_generation(),
        })
        .map_err(|_| transport::unavailable())?;
        Ok(receipt)
    })
    .await
}

fn check_mode() -> V1Result<()> {
    if respire_app::service::service_paused()
        || crate::host_hooks::background_paused()
        || crate::rpc_worker::STOPPING.load(std::sync::atomic::Ordering::Acquire)
    {
        return Err(transport::unavailable());
    }
    Ok(())
}

pub(crate) struct PendingSync {
    job: Job,
    admission: Admission,
    pub(crate) generation: usize,
}

impl PendingSync {
    pub(crate) fn run(self) -> bool {
        let live = transport::with_scope(self.job.scope(), || {
            check_mode()?;
            self.job.start()
        });
        if !matches!(live, Ok(true)) {
            return false;
        }
        let result = (|| {
            let (worker, boundary) = match self.admission {
                Admission::Bound(worker, boundary) => (worker, boundary),
                Admission::Bind(pull) => {
                    let control = DispatchSync(Some(&self.job), self.job.scope().clone(), pull.worker(), self.generation);
                    let heads = control.handle_expiry(pull.pull(|| control.dispatch(Worker::validate_binding)))?;
                    control.dispatch(move |_, selection| {
                        heads.publish(selection)?;
                        Ok((selection.admit_worker()?, selection.store.outgoing_boundary()?))
                    })?
                }
            };
            let control = DispatchSync(Some(&self.job), self.job.scope().clone(), worker, self.generation);
            control.sync(boundary)
        })();
        let cancelled = result.as_ref().is_err_and(|error| {
            error.is::<Cancelled>() || error.is::<ScopeChanged>()
        });
        crate::sync_flow::record_sync_result(self.generation, (!cancelled).then_some(&result));
        match result {
            Ok(stats) => {
                self.job.finish(Phase::Completed);
                if let Err(error) = crate::rpc_serve::deliver_post_sync(stats.pulled, stats.pushed)
                {
                    eprintln!("command=sync status=warn mode=rest host_plugin_error={error:#}");
                }
                true
            }
            Err(_) if cancelled => {
                self.job.finish(Phase::Cancelled);
                false
            }
            Err(error) => {
                eprintln!("command=sync status=fail mode=rest error={error:#}");
                self.job.finish(Phase::Failed);
                false
            }
        }
    }
}

#[derive(Debug)]
struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("sync operation cancelled")
    }
}

impl std::error::Error for Cancelled {}

pub(crate) struct DispatchSync<'a>(Option<&'a Job>, transport::RestScope, Worker, usize);

impl DispatchSync<'static> {
    /// Capture the selected worker and its boundary together under the existing
    /// serving lease. No connection or child authority survives this callback.
    pub(crate) fn admit(generation: usize) -> Result<(Self, i64)> {
        crate::rpc_worker::check_sync_context(generation)?;
        let scope = transport::capture_sync_scope()
            .map_err(|_| anyhow::anyhow!("sync admission unavailable"))?;
        let (worker, boundary) = rest_dispatch::submit_sync(scope.clone(), move |ctx| {
            check_mode()?;
            if crate::rpc_worker::global_generation() != generation {
                return Ok(Err(ScopeChanged.into()));
            }
            Ok(selected(ctx, |selection| {
                Ok((selection.admit_worker()?, selection.store.outgoing_boundary()?))
            }))
        }).map_err(|_| anyhow::anyhow!("sync admission unavailable"))??;
        Ok((Self(None, scope, worker, generation), boundary))
    }
}

impl DispatchSync<'_> {
    fn sync(&self, boundary: i64) -> Result<sync::SyncStats> {
        let remote = self.dispatch(|worker, selection| worker.before_send(selection))?;
        self.handle_expiry(sync::sync_with_access(&remote, self, Some(boundary)))
    }

    pub(crate) fn with_retry(&self, boundary: i64) -> Result<sync::SyncStats> {
        let result = crate::sync_flow::run_sync_attempts(|| self.sync(boundary));
        crate::sync_flow::record_sync_result(self.3, Some(&result));
        result
    }

    pub(crate) fn with_store<T: Send + 'static>(&self,
        action: impl FnOnce(&respire_app::transport::local::LocalStore) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        self.dispatch(move |worker, selection| worker.apply(selection, action))
    }

    fn handle_expiry<T>(&self, result: Result<T>) -> Result<T> {
        if result.as_ref().is_err_and(|e| e.is::<respire_app::transport::remote::SyncExpired>()) {
            self.dispatch(Worker::expired)?;
            return Err(ScopeChanged.into());
        }
        result
    }

    fn dispatch<T: Send + 'static>(&self,
        action: impl FnOnce(&Worker, &Selection<'_>) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let worker = self.2.clone();
        let entry = self.0.map(Job::entry);
        let generation = self.3;
        rest_dispatch::submit_sync(self.1.clone(), move |ctx| {
            check_mode()?;
            if entry.as_ref().map(|entry| entry.cancelled()).transpose()?.unwrap_or(false)
                || crate::rpc_worker::global_generation() != generation {
                return Ok(Err(Cancelled.into()));
            }
            Ok(selected(ctx, |selection| action(&worker, selection)))
        }).map_err(|_| anyhow::anyhow!("sync admission unavailable"))?
    }
}

impl SyncAccess for DispatchSync<'_> {
    fn progress(&self, phase: &str) {
        let percent = match phase {
            "capabilities" => 5,
            "pull" => 15,
            "push" => 40,
            "materialize" => 65,
            "conflicts" => 80,
            "verify" => 95,
            _ => return,
        };
        if let Some(job) = self.0 { let _ = job.progress(percent); }
    }

    fn local<T: Send + 'static>(
        &self,
        action: impl FnOnce(SyncLocal<'_>) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        self.dispatch(move |worker, selection| worker.sync_local(selection, action))
    }

    fn remote<T>(&self, action: impl FnOnce() -> Result<T>) -> Result<T> {
        self.dispatch(|worker, selection| worker.validate_send(selection))?;
        // An issued network request may finish. The next local phase rechecks authority.
        action()
    }

    fn begin_epoch(&self, epoch: String) -> Result<bool> {
        let generation = self.3;
        self.local(move |local| {
            let requeued = local.begin_epoch(&epoch)?;
            if requeued {
                crate::rpc_worker::invalidate_sync_boundary(generation)?;
            }
            Ok(requeued)
        })
    }
}
