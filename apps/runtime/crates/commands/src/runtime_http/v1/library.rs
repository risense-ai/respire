//! Explicit local initialization and legacy conversion, serialized with other owner transitions.
use super::{owner_control, owner_request, transport, Problem, V1Result};
use crate::rpc_serve::{self, StoreState};
use axum::{extract::Request, http::{header, StatusCode}, response::Response};
use respire_app::{lock::LibraryLock, service, transport::local::LocalStore};
use std::net::SocketAddr;
use tokio::sync::oneshot;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Destination {
    instance_id: String,
    generation: u64,
    data_dir: std::path::PathBuf,
}

#[derive(Clone, Copy)]
pub(super) enum Action { Create, Migrate }

pub(crate) struct Transition {
    action: Action,
    destination: Destination,
    bearer: transport::AuthCred,
    reply: oneshot::Sender<V1Result<()>>,
}

pub(super) async fn initialize(action: Action, request: Request, peer: SocketAddr, bound: SocketAddr) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    owner_request::admit_loopback_only(&parts, peer, bound)?;
    if parts.uri.query().is_some() || parts.headers.contains_key(header::ORIGIN)
        || parts.headers.contains_key(header::COOKIE) {
        return Err(transport::invalid());
    }
    let bearer = transport::require_local_bearer(&parts, peer, bound).await?;
    let destination = transport::json_object(body, 8192).await?;
    let (reply, receive) = oneshot::channel();
    owner_control::transition_library(Transition { action, destination, bearer, reply })?;
    receive.await.map_err(|_| transport::unavailable())??;
    let status = match action {
        Action::Create => StatusCode::CREATED,
        Action::Migrate => StatusCode::OK,
    };
    transport::json_response(status, serde_json::json!({"local":"ready"}))
}

impl Transition {
    pub(crate) fn run(self, slot: &mut Option<LocalStore>, lock: &LibraryLock) {
        let result = self.initialize(slot, lock);
        let _ = self.reply.send(result);
    }

    fn initialize(&self, slot: &mut Option<LocalStore>, lock: &LibraryLock) -> V1Result<()> {
        let _scope = rpc_serve::SCOPE_EXECUTION.try_write().map_err(|_| transport::unavailable())?;
        if !transport::bearer_is_current(&self.bearer) {
            return Err(transport::unauthorized());
        }
        let target = &self.destination;
        let expected = match self.action {
            Action::Create => StoreState::Uninitialized,
            Action::Migrate => StoreState::LockedLegacy,
        };
        if slot.is_some() || rpc_serve::store_state() != expected
            || !rpc_serve::v1_health_identity().is_some_and(|(state, id)| state != "starting" && id == target.instance_id)
            || crate::rpc_worker::wire_generation() != target.generation
            || rpc_serve::verified_health_profile().as_ref() != Some(&target.data_dir)
            || service::off_mode() || crate::host_hooks::background_paused() || self.reply.is_closed() {
            return Err(Problem::new(StatusCode::CONFLICT, "library_conflict", "Library destination changed"));
        }
        let store = match self.action {
            Action::Create => service::create_local_library(lock).map_err(|_| transport::unavailable())?,
            Action::Migrate => {
                let result = lock.migrate_selected_preview(|| self.reply.is_closed()
                    || !transport::bearer_is_current(&self.bearer)
                    || crate::rpc_worker::STOPPING.load(std::sync::atomic::Ordering::Acquire));
                respire_app::auth::clear_runtime_session().map_err(|_| transport::unavailable())?;
                result.map_err(|_| Problem::new(StatusCode::CONFLICT, "migration_incomplete",
                    "Migration incomplete. Check the original credentials and recovery state."))?;
                service::open_runtime_store(lock).map_err(|_| transport::unavailable())?.0
            }
        };
        *slot = Some(store);
        StoreState::Structured.publish();
        rpc_serve::advance_generation(crate::rpc_worker::sync_generation())
            .map_err(|_| transport::unavailable())?;
        rpc_serve::context_changed();
        Ok(())
    }
}
