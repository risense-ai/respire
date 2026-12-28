//! Live scoped owner authority and bounded work for the existing serving dispatcher.
use axum::{
    http::{header, request::Parts, StatusCode},
    response::Response,
};
use respire_app::{lock::LibraryLock, transport::local::LocalStore};
use std::{
    collections::VecDeque,
    sync::{mpsc, Mutex, OnceLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::oneshot;

use super::{
    owner_native::NativeOwner,
    owner_operations::OwnerCall,
    owner_scope::{LeaseTicket, OwnerAction, OwnerBinding},
    problem::{Problem, V1Result},
};

pub(super) mod model_work;
mod local_logout;

static ACTIVE: Mutex<Option<NativeOwner>> = Mutex::new(None);
static QUEUE: OnceLock<mpsc::SyncSender<DispatchWork>> = OnceLock::new();
static DISPATCH_LIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static LOCAL_BUDGET: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(WORK_LIMIT);
pub(super) static AUTH_BUDGET: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(16);
const WORK_LIMIT: usize = 16;
const WORK_DEADLINE: Duration = Duration::from_secs(2);
const REFRESH_INTERVAL: Duration = Duration::from_millis(250);

pub(crate) enum OwnerTransition {
    Logout(SoftLogout),
    Library(super::library::Transition),
}

enum DispatchWork {
    Library(super::library::Transition),
    SoftLogout(SoftLogout),
    Scoped(Work),
    Local(PendingLocal),
    ModelSwitch(Box<super::operations::model_switch::PendingSwitch>),
}

type PendingLocal = (super::rest_dispatch::Work, tokio::sync::SemaphorePermit<'static>);

/// Internal queue entry. Only a purpose-authorized host request may construct one.
pub(crate) struct SoftLogout {
    local: bool,
    owner: OwnerBinding,
    id: String,
    key: String,
    params: respire_protocol::identity_write_control::HostIdentityWriteParams,
    reply: oneshot::Sender<anyhow::Result<()>>,
}

impl SoftLogout {
    fn begin_drain(&self, held: &LibraryLock) -> bool {
        !self.reply.is_closed() && with_active(|native, live| {
            use sha2::{Digest, Sha256};
            let account_id = format!("{:x}", Sha256::digest(live.account.as_bytes()));
            let matches = native.matches(live) && *live == self.owner
                && self.params.binding.profile == live.canonical_profile
                && self.params.binding.launch_id == live.instance.to_string()
                && self.params.binding.expected_account_id.as_deref() == Some(account_id.as_str())
                && held.protects(&live.canonical_profile).unwrap_or(false);
            // Fence new unlocks before releasing the verified owner scope.
            Ok(matches && crate::rpc_worker::STOPPING.compare_exchange(false, true,
                std::sync::atomic::Ordering::AcqRel, std::sync::atomic::Ordering::Acquire).is_ok())
        }).unwrap_or(false)
    }

    pub(crate) fn finish(self, held: &LibraryLock, clean: bool) {
        let outcome = (|| {
            anyhow::ensure!(clean, "logout resource cleanup incomplete");
            let receipt = respire_app::login_transaction::serving_soft_logout(
                held, &self.id, &self.key, &self.params)?;
            anyhow::ensure!(receipt.operation_id == self.id && receipt.outcome ==
                respire_protocol::identity_write_control::HostIdentityWriteOutcome::Committed,
                "logout journal did not confirm the admitted operation");
            Ok(())
        })();
        let _ = self.reply.send(outcome);
    }
}

pub(super) enum OwnerAuth {
    NativeLease(LeaseTicket),
    VerifiedOwner(OwnerBinding),
    LanToken([u8; 32]),
}

struct Work {
    call: OwnerCall,
    auth: OwnerAuth,
    started: Instant,
    deadline: Instant,
    reply: oneshot::Sender<V1Result<Response>>,
}

pub(crate) struct OwnerDispatch {
    receiver: mpsc::Receiver<DispatchWork>,
    model_receiver: mpsc::Receiver<model_work::Work>,
    pending_local: VecDeque<PendingLocal>,
    last_refresh: Option<Instant>,
    switching: Option<super::operations::model_switch::RunningSwitch>,
    startup_swept: bool,
    swept_profiles: std::collections::BTreeSet<std::path::PathBuf>,
}

pub(crate) fn start_dispatch() -> Option<OwnerDispatch> {
    let (sender, receiver) = mpsc::sync_channel(WORK_LIMIT);
    QUEUE.set(sender).ok()?;
    DISPATCH_LIVE.store(true, std::sync::atomic::Ordering::Release);
    Some(OwnerDispatch {
        receiver,
        model_receiver: model_work::start()?,
        pending_local: VecDeque::new(),
        last_refresh: None,
        switching: None,
        startup_swept: false,
        swept_profiles: std::collections::BTreeSet::new(),
    })
}

impl OwnerDispatch {
    pub(crate) fn tick(&mut self, store: Option<&LocalStore>, ownership: &LibraryLock) -> Option<OwnerTransition> {
        if !self.startup_swept {
            self.startup_swept = true;
            if let Ok(dir) = respire_app::service::data_dir().canonicalize() {
                if ownership.protects(&dir).unwrap_or(false) {
                    super::operations::backup_import::sweep_orphaned_stages(&dir, ownership);
                    self.swept_profiles.insert(dir);
                }
            }
        }
        let now = Instant::now();
        if self
            .last_refresh
            .is_none_or(|last| now.duration_since(last) >= REFRESH_INTERVAL)
        {
            self.last_refresh = Some(now);
            refresh(store.is_some(), ownership, &mut self.swept_profiles);
            super::operations::backup_import::reap_stale();
        }
        super::light_snapshot::refresh(store, ownership);
        for _ in 0..WORK_LIMIT {
            match self.receiver.try_recv() {
                Ok(DispatchWork::Library(work)) => return Some(OwnerTransition::Library(work)),
                Ok(DispatchWork::SoftLogout(work)) => {
                    if work.local { work.finish_local(ownership); }
                    else if work.begin_drain(ownership) { return Some(OwnerTransition::Logout(work)); }
                }
                Ok(DispatchWork::Scoped(work)) => service_work(work, store, ownership),
                Ok(DispatchWork::Local(work)) => self.pending_local.push_back(work),
                Ok(DispatchWork::ModelSwitch(work)) if self.switching.is_none() => {
                    self.switching = work.launch(store, ownership);
                }
                Ok(DispatchWork::ModelSwitch(_)) => {}
                Err(_) => break,
            }
        }
        for _ in 0..self.pending_local.len() {
            let Some((work, permit)) = self.pending_local.pop_front() else { break };
            if let Some(pending) = super::rest_dispatch::service(work, store, ownership) {
                self.pending_local.push_front((pending, permit));
                break;
            }
        }
        if self.switching.as_mut().is_some_and(|switch| switch.tick(store, ownership)) {
            self.switching = None;
        }
        if let Ok(work) = self.model_receiver.try_recv() {
            model_work::service(work, store, ownership);
        }
        None
    }
}

impl Drop for OwnerDispatch {
    fn drop(&mut self) {
        DISPATCH_LIVE.store(false, std::sync::atomic::Ordering::Release);
        revoke();
    }
}

pub(super) fn dispatch_live() -> bool {
    DISPATCH_LIVE.load(std::sync::atomic::Ordering::Acquire)
}

pub(crate) fn revoke() {
    super::light_snapshot::clear();
    if let Ok(mut slot) = ACTIVE.lock() {
        *slot = None;
    }
}

fn refresh(
    ready: bool,
    ownership: &LibraryLock,
    swept_profiles: &mut std::collections::BTreeSet<std::path::PathBuf>,
) {
    if !ready
        || !crate::rpc_serve::store_ready()
        || crate::rpc_worker::STOPPING.load(std::sync::atomic::Ordering::Acquire)
    {
        revoke();
        return;
    }
    let observed = crate::rpc_serve::try_verified_owner_scope(
        |account, profile, instance, generation, vault_epoch| {
            if !ownership.protects(profile).unwrap_or(false) {
                revoke();
                return;
            }
            if swept_profiles.insert(profile.to_owned()) {
                super::operations::backup_import::sweep_orphaned_stages(profile, ownership);
            }
            let live = binding(account, profile, instance, generation, vault_epoch);
            let base = crate::rpc_worker::runtime_dir();
            if let Ok(mut slot) = ACTIVE.lock() {
                if let Some(state) = slot.as_mut() {
                    if state.synchronize(&live).is_err() || !state.provider_live(&base) {
                        *slot = None;
                    }
                } else {
                    *slot = NativeOwner::establish(&base, live).ok();
                }
            }
        },
    );
    if matches!(observed, Ok(None)) {
        revoke();
    }
}

fn binding(
    account: &str,
    profile: &std::path::Path,
    instance: uuid::Uuid,
    generation: u64,
    vault_epoch: uuid::Uuid,
) -> OwnerBinding {
    OwnerBinding {
        account: account.to_owned(),
        canonical_profile: profile.to_owned(),
        instance,
        generation,
        vault_epoch,
    }
}

pub(super) fn with_active<T>(
    run: impl FnOnce(&mut NativeOwner, &OwnerBinding) -> V1Result<T>,
) -> V1Result<T> {
    crate::rpc_serve::with_verified_owner_scope(
        |account, profile, instance, generation, vault_epoch| {
            with_bound_native(
                &binding(account, profile, instance, generation, vault_epoch),
                run,
            )
        },
    )
    .unwrap_or_else(|| Err(unavailable()))
}

fn with_bound_native<T>(
    live: &OwnerBinding,
    run: impl FnOnce(&mut NativeOwner, &OwnerBinding) -> V1Result<T>,
) -> V1Result<T> {
    let mut owned = ACTIVE.lock().map_err(|_| unavailable())?;
    let owner = owned.as_mut().ok_or_else(unavailable)?;
    if !owner.provider_live(&crate::rpc_worker::runtime_dir()) {
        *owned = None;
        return Err(unavailable());
    }
    run(owner, live)
}

pub(super) fn capable() -> bool {
    QUEUE.get().is_some() && with_active(|owner, live| Ok(owner.matches(live))).unwrap_or(false)
}

pub(super) fn admit_action(parts: &Parts, action: OwnerAction) -> V1Result<LeaseTicket> {
    with_active(|owner, live| {
        if !owner.matches(live) {
            return Err(unavailable());
        }
        let (scheme, token) = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split_once(' '))
            .ok_or_else(unauthorized)?;
        if !scheme.eq_ignore_ascii_case("Bearer") {
            return Err(unauthorized());
        }
        owner
            .ticket(live, token, action)
            .map_err(|_| unauthorized())
    })
}

const CREATE_GRANT_SCOPE_MASK: u8 = 1 << 6;

pub(super) fn screen_create_grant_proof(parts: &Parts) -> V1Result<String> {
    let proof = parts
        .headers
        .get("x-respire-handshake-proof")
        .and_then(|value| value.to_str().ok())
        .ok_or_else(unauthorized)?
        .to_owned();
    with_active(|owner, live| {
        if !owner.matches(live) {
            return Err(unavailable());
        }
        let wall = wall_ms().ok_or_else(unavailable)?;
        owner
            .screen_scoped(live, &proof, CREATE_GRANT_SCOPE_MASK, wall)
            .map_err(|_| unauthorized())?;
        Ok(proof)
    })
}

pub(super) fn consume_create_grant_proof(proof: &str) -> V1Result<OwnerAuth> {
    with_active(|owner, live| {
        if !owner.matches(live) {
            return Err(unavailable());
        }
        let wall = wall_ms().ok_or_else(unavailable)?;
        owner
            .consume_scoped(live, proof, CREATE_GRANT_SCOPE_MASK, wall)
            .map_err(|_| unauthorized())?;
        Ok(OwnerAuth::VerifiedOwner(live.clone()))
    })
}

/// No unbounded background queue of requests that hold owner/session I/O.
pub(super) async fn bounded_blocking<T: Send + 'static>(
    run: impl FnOnce() -> V1Result<T> + Send + 'static,
) -> V1Result<T> {
    bounded_on(&AUTH_BUDGET, run).await
}

pub(super) async fn bounded_on<T: Send + 'static>(
    budget: &'static tokio::sync::Semaphore,
    run: impl FnOnce() -> V1Result<T> + Send + 'static,
) -> V1Result<T> {
    let started = Instant::now();
    let permit = budget.try_acquire().map_err(|_| busy())?;
    let worker = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        run()
    });
    match tokio::time::timeout(WORK_DEADLINE, worker).await {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => Err(super::transport::unavailable()),
        Err(_) => Err(busy().with_phase_since("check_timeout", started)),
    }
}

pub(super) fn transition_library(work: super::library::Transition) -> V1Result<()> {
    send_dispatch(DispatchWork::Library(work))
}

fn send_dispatch(work: DispatchWork) -> V1Result<()> {
    QUEUE.get().ok_or_else(busy)?.try_send(work).map_err(|_| busy())?;
    crate::rpc_serve::wake_dispatcher();
    Ok(())
}

pub(super) fn enqueue_rest(work: super::rest_dispatch::Work) -> V1Result<()> {
    let permit = LOCAL_BUDGET.try_acquire().map_err(|_| busy())?;
    send_dispatch(DispatchWork::Local((work, permit)))
}

pub(super) fn enqueue_model_switch(work: super::operations::model_switch::PendingSwitch) -> V1Result<()> {
    send_dispatch(DispatchWork::ModelSwitch(Box::new(work)))
}

pub(super) async fn submit(
    call: OwnerCall,
    auth: OwnerAuth,
    deadline: Instant,
) -> V1Result<Response> {
    let started = Instant::now();
    if started >= deadline {
        return Err(busy().with_phase_since("queue_timeout", started));
    }
    let is_create_grant = matches!(call, OwnerCall::CreateGrant { .. });
    let (reply, receiver) = oneshot::channel();
    send_dispatch(DispatchWork::Scoped(Work { call, auth, started, deadline, reply }))?;
    match tokio::time::timeout_at(tokio::time::Instant::from_std(deadline), receiver).await {
        Ok(Ok(result)) => result,
        _ if is_create_grant => Err(Problem::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "grant_create_outcome_unknown",
            "Grant creation outcome unknown",
        ).with_phase_since("commit_unknown", started)),
        Ok(Err(_)) => Err(super::transport::unavailable()),
        Err(_) => Err(busy().with_phase_since("queue_timeout", started)),
    }
}

fn service_work(work: Work, store: Option<&LocalStore>, ownership: &LibraryLock) {
    let Work {
        call,
        auth,
        started,
        deadline,
        reply,
    } = work;
    if reply.is_closed() || Instant::now() >= deadline {
        let _ = reply.send(Err(busy().with_phase_since("queue_timeout", started)));
        return;
    }
    let mut reply = Some(reply);
    let _ = crate::rpc_serve::with_verified_owner_store_scope(
        |account, profile, instance, generation, vault_epoch, library| {
            let result = (|| {
                let store = store
                    .filter(|_| ownership.protects(profile).unwrap_or(false))
                    .ok_or_else(unavailable)?;
                let action = call.action();
                let execute = |recheck: &mut dyn FnMut() -> V1Result<()>| {
                    recheck()?;
                    let current = || reply.as_ref().is_some_and(|sender| !sender.is_closed())
                        && Instant::now() < deadline;
                    if !current() {
                        return Err(busy());
                    }
                    let Some(space) = library.active_device_space(ownership)
                        .map_err(|_| super::transport::unavailable())?
                    else {
                        recheck()?;
                        if !current() {
                            return Err(busy());
                        }
                        return call.run(store, false);
                    };
                    // Same verified Vault, account/profile/instance/generation
                    // and credential apply to the child store too.
                    library.with_device_space_store(ownership, &space, current, |child_store| {
                        recheck()?;
                        if !current() {
                            return Err(busy());
                        }
                        call.run(child_store, true)
                    }).map_err(|_| super::transport::unavailable())?
                        .ok_or_else(super::transport::unavailable)?
                };
                match auth {
                    OwnerAuth::NativeLease(ticket) => {
                        let live = binding(account, profile, instance, generation, vault_epoch);
                        with_bound_native(&live, |owner, live| {
                            execute(&mut || {
                                owner.recheck(live, &ticket, action).map_err(|_| unauthorized())
                            })
                        })
                    }
                    OwnerAuth::VerifiedOwner(bound) => {
                        let live = binding(account, profile, instance, generation, vault_epoch);
                        with_bound_native(&live, |owner, live| {
                            execute(&mut || {
                                if *live == bound && owner.matches(live) {
                                    Ok(())
                                } else {
                                    Err(unauthorized())
                                }
                            })
                        })
                    }
                    OwnerAuth::LanToken(fp) => execute(&mut || {
                        if super::super::lan_auth::lan_record_is_current(&fp) {
                            Ok(())
                        } else {
                            Err(unauthorized())
                        }
                    }),
                }
            })();
            if let Some(sender) = reply.take() {
                let _ = sender.send(result);
            }
        },
    );
    if let Some(sender) = reply {
        let _ = sender.send(Err(busy()));
    }
}

pub(super) fn wall_ms() -> Option<u64> {
    u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_millis(),
    )
    .ok()
}

pub(super) fn unavailable() -> Problem {
    Problem::new(StatusCode::NOT_FOUND, "route_not_found", "Route not found")
}

fn unauthorized() -> Problem {
    Problem::new(
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "Authentication required",
    )
    .bearer_challenge()
}

fn busy() -> Problem {
    Problem::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "runtime_unavailable",
        "Runtime unavailable",
    ).with_phase("queue_full")
}

/// Handle the bodyless logout request from a verified native owner.
pub(super) async fn host_logout(request: axum::extract::Request, peer: std::net::SocketAddr,
    bound: std::net::SocketAddr) -> V1Result<Response> {
    use respire_protocol::{ControlBinding, HostAuthIdentity, identity_write_control::{
        HostIdentityWriteOperation, HostIdentityWriteParams, HOST_IDENTITY_WRITE_SCHEMA_V}};
    let (parts, body) = request.into_parts();
    super::owner_request::admit_loopback_only(&parts, peer, bound)?;
    if parts.method != axum::http::Method::POST || parts.uri.path() != "/v1/host/transactions/logout"
        || parts.uri.query().is_some() || parts.headers.contains_key(header::COOKIE)
        || parts.headers.contains_key(header::ORIGIN) { return Err(unauthorized()); }
    let field = |name| super::owner_request::single(&parts.headers, name)
        .ok().flatten().ok_or_else(unauthorized);
    let id = uuid::Uuid::parse_str(field("x-respire-operation-id")?).map_err(|_| unauthorized())?;
    let proof = field("x-respire-host-proof")?.to_owned();
    let mut revision = [0; 32];
    hex::decode_to_slice(field("x-respire-session-revision")?, &mut revision).map_err(|_| unauthorized())?;
    tokio::time::timeout(Duration::from_secs(1), axum::body::to_bytes(body, 0)).await
        .map_err(|_| busy())?.map_err(|_| Problem::new(StatusCode::BAD_REQUEST, "invalid_body", "Expected empty body"))?;
    let (send, receive) = oneshot::channel();
    bounded_blocking(move || with_active(|native, live| {
        if !native.matches(live) { return Err(unauthorized()); }
        native.authorize_logout(live, id, &revision, &proof, wall_ms().ok_or_else(unavailable)?)
            .map_err(|_| unauthorized())?;
        let identity = respire_app::login_transaction::serving_logout_identity(&live.canonical_profile, &revision)
            .map_err(|_| unauthorized())?;
        let HostAuthIdentity::Bound { account_id, .. } = &identity else { return Err(unauthorized()); };
        let account_id = account_id.clone();
        let local = respire_app::auth::RuntimeLibrary::local_profile_owner(&live.canonical_profile)
            .map_err(|_| unavailable())?.is_some();
        let root = respire_app::service::main_data_dir().canonicalize().map_err(|_| unavailable())?;
        respire_app::login_transaction::verify_locked_auth_identity(&root, &live.canonical_profile, &identity)
            .map_err(|_| unauthorized())?;
        let params = HostIdentityWriteParams { schema_version: HOST_IDENTITY_WRITE_SCHEMA_V,
            binding: ControlBinding { installation_root: root, profile: live.canonical_profile.clone(),
                launch_id: live.instance.to_string(), expected_account_id: Some(account_id) },
            identity: identity.clone(), source_identity: identity, operation: HostIdentityWriteOperation::Logout { full: false } };
        send_dispatch(DispatchWork::SoftLogout(SoftLogout {
            local, owner: live.clone(), id: id.to_string(), key: id.to_string(), params, reply: send,
        }))
    })).await?;
    tokio::time::timeout(Duration::from_secs(30), receive).await.map_err(|_| busy())?
        .map_err(|_| busy())?.map_err(|_| busy())?;
    use axum::response::IntoResponse;
    Ok(([(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, "no-store")], r#"{"status":"completed"}"#).into_response())
}

/// Require a one-shot native owner proof bound to the operation UUID, archive digest, and target library.
pub(super) async fn authorize_backup_restore(
    operation_id: uuid::Uuid,
    archive_sha256: [u8; 32],
    target_sha256: [u8; 32],
    proof: String,
) -> V1Result<OwnerBinding> {
    bounded_blocking(move || {
        with_active(|owner, live| {
            if !owner.matches(live) {
                return Err(unauthorized());
            }
            let now = wall_ms().ok_or_else(unavailable)?;
            owner
                .consume_backup_restore(
                    live,
                    *operation_id.as_bytes(),
                    archive_sha256,
                    target_sha256,
                    &proof,
                    now,
                )
                .map_err(|_| unauthorized())?;
            Ok(live.clone())
        })
    })
    .await
}
