//! Execute the production arms with a delayed phase handoff, real session
//! revocation and loopback transport. No release hook or alternate sync adapter.
use anyhow::{anyhow, Context, Result};
use respire_app::{auth, lock::LibraryLock, service, transport::local::LocalStore, MemoryTransport};
use crate::output::{Item as OutputItem, Status as OutputStatus, ResultEnvelope};
use crate::sync_flow::{read_remote_sync_history, sync_tracked};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{cell::{Cell, RefCell}, sync::mpsc, time::Duration};

thread_local! {
    static PHASE: Cell<usize> = const { Cell::new(0) };
    static REVOKE_PHASE: Cell<usize> = const { Cell::new(2) };
    static HANDOFF: RefCell<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>> = const { RefCell::new(None) };
}

fn sync_phase<T>(action: impl FnOnce() -> Result<T>) -> Result<T> {
    let phase = PHASE.with(|value| { let next = value.get() + 1; value.set(next); next });
    if phase == REVOKE_PHASE.with(Cell::get) {
        if let Some((ready, done)) = HANDOFF.with(|value| value.borrow_mut().take()) {
            ready.send(())?;
            done.recv_timeout(Duration::from_secs(5))?;
        }
    }
    crate::sync_flow::sync_phase(action)
}

fn build_local() -> Result<LocalStore> { service::open_store() }
fn emit_result(_: ResultEnvelope) -> Result<()> { Ok(()) }

fn conflicts(refresh: bool, id: Option<String>, all: bool) -> Result<()> {
    include!("engine/parts/dispatch_sync_conflicts.rs");
    Ok(())
}

fn history(remote: bool, local_conflicts: bool, id: Option<String>, after: Option<String>) -> Result<()> {
    include!("engine/parts/dispatch_sync_history.rs");
    Ok(())
}

struct Fixture {
    store: LocalStore,
    cloud: tiny_http::Server,
    _ownership: LibraryLock,
    _profile: ProfileGuard,
    _root: tempfile::TempDir,
}

struct ProfileGuard(Option<std::ffi::OsString>);

impl Drop for ProfileGuard {
    fn drop(&mut self) {
        let _ = auth::clear_runtime_session();
        match &self.0 {
            Some(value) => std::env::set_var("RSRS_DATA_DIR", value),
            None => std::env::remove_var("RSRS_DATA_DIR"),
        }
    }
}

impl Fixture {
    fn new() -> Result<Self> {
        let root = tempfile::tempdir()?;
        let profile = root.path().canonicalize()?;
        let guard = ProfileGuard(std::env::var_os("RSRS_DATA_DIR"));
        std::env::set_var("RSRS_DATA_DIR", &profile);
        let ownership = LibraryLock::try_acquire(&profile)?;
        let store = service::create_local_library(&ownership)?;
        let scope = auth::RuntimeLibrary::open_local_parent(&ownership, &store)?;
        let cloud = loop {
            let server = tiny_http::Server::http("127.0.0.1:0")
                .map_err(|error| anyhow!(error.to_string()))?;
            if server.server_addr().to_ip().context("loopback address")?.port() != 15169 { break server; }
        };
        let address = format!("http://{}", cloud.server_addr());
        let (password, urk, salt, wrapped, nonce) = auth::new_vault_v4()?;
        let path = auth::write_session_json(&json!({"user":"alice", "addr":address,
            "token":"synthetic-cloud", "vault_version":4, "kdf_salt":salt,
            "wrapped_urk":wrapped,"urk_nonce":nonce}))?;
        auth::supply_runtime_session(serde_json::from_value(json!({
            "schema_version":1,"profile":profile,
            "session_sha256":format!("{:x}",Sha256::digest(std::fs::read(path)?)),
            "instance_id":uuid::Uuid::new_v4().to_string(),"generation":1,"super_password":password
        }))?)?;
        store.bind_after_pull(&scope, "alice", &address, &Default::default())?;
        respire_app::login_transaction::local_binding::BoundSync::open(&store)?;
        store.begin_sync_epoch("epoch")?;
        let keys = respire_app::SessionKeys::from_urk(urk)?;
        let record = respire_app::memory::model::LocalRecord {
            id:"entry".into(),user:"alice".into(),deleted:false,updated_at:"2026-01-01T00:00:00Z".into(),
            payload:serde_json::from_value(json!({"kind":"context","title":"kept",
            "content":"local content survives logout","tags":"","user":"author","updated_at":"inner",
            "created_at":"created","computer":"fixture","project":""}))?,
        };
        let blob = respire_app::MemoryEngine::seal_record(&keys, record)?;
        store.apply_page(&keys, &respire_app::transport::protocol::Page {
            epoch:"epoch".into(),cursor:1,until:1,has_more:false,total:1,alive:1,
            changes:vec![respire_app::transport::protocol::Change {
                rev:1,blob,status:"conflict_saved".into(),op_id:Some("rejected".into())
            }],
        }, false)?;
        PHASE.with(|value| value.set(0));
        REVOKE_PHASE.with(|value| value.set(2));
        Ok(Self {_root:root,_ownership:ownership,store,cloud,_profile:guard})
    }

    fn analysis(&self) -> Result<i64> {
        let db = rusqlite::Connection::open_with_flags(self.store.database_path().context("database")?,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        Ok(db.query_row("SELECT count(*) FROM sync_conflict_analysis",[],|row| row.get(0))?)
    }
}

fn revoke_at_handoff(action: impl FnOnce() -> Result<()>) -> Result<Result<()>> {
    let (ready, admitted) = mpsc::channel();
    let (done, revoked) = mpsc::channel();
    HANDOFF.with(|value| *value.borrow_mut() = Some((ready,revoked)));
    std::thread::scope(|threads| {
        let logout = threads.spawn(move || -> Result<()> {
            admitted.recv_timeout(Duration::from_secs(5))?;
            std::thread::sleep(Duration::from_millis(30));
            let _identity = crate::rpc_serve::SCOPE_EXECUTION.write().map_err(|_| anyhow!("identity lock"))?;
            auth::logout(false)?;
            auth::clear_runtime_session()?;
            done.send(())?;
            Ok(())
        });
        let result = action();
        logout.join().map_err(|_| anyhow!("logout thread panicked"))??;
        Ok(result)
    })
}

#[test]
fn conflict_analysis_rechecks_binding_after_delayed_soft_logout() -> Result<()> {
    check_conflict_revocation(2)
}

#[test]
fn conflict_listing_rechecks_binding_after_delayed_soft_logout() -> Result<()> {
    check_conflict_revocation(4)
}

fn check_conflict_revocation(phase: usize) -> Result<()> {
    let _serial = crate::TEST_ENV_LOCK.lock().map_err(|_| anyhow!("fixture lock"))?;
    let fixture = Fixture::new()?;
    REVOKE_PHASE.with(|value| value.set(phase));
    let before = fixture.store.local_history(None)?;
    let result = revoke_at_handoff(|| conflicts(false,None,false))?;
    let expected = i64::from(phase == 4);
    assert_eq!(fixture.analysis()?,expected,"captured keys wrote analysis after logout");
    assert!(result.unwrap_err().to_string().contains("sync owner or credentials changed"));
    assert_eq!(fixture.store.local_history(None)?,before);
    conflicts(false,None,false)?;
    fixture.store.local_history(None)?;
    assert_eq!(fixture.analysis()?,expected);
    Ok(())
}

#[test]
fn remote_history_rechecks_binding_before_capabilities_after_logout() -> Result<()> {
    let _serial = crate::TEST_ENV_LOCK.lock().map_err(|_| anyhow!("fixture lock"))?;
    let fixture = Fixture::new()?;
    let requests = std::thread::scope(|threads| -> Result<usize> {
        let (finished, stop) = mpsc::channel::<()>();
        let listener = &fixture.cloud;
        let cloud = threads.spawn(move || -> Result<usize> {
            let mut count = 0;
            loop {
                if let Some(request) = listener.recv_timeout(Duration::from_millis(20))? {
                    assert_eq!(request.url(),"/sync/capabilities");
                    assert!(auth::read_session_json()?["token"].is_null());
                    request.respond(tiny_http::Response::empty(404))?;
                    count += 1;
                }
                if !matches!(stop.try_recv(),Err(mpsc::TryRecvError::Empty)) { return Ok(count); }
            }
        });
        let result = revoke_at_handoff(|| history(true,false,None,None));
        drop(finished);
        let count = cloud.join().map_err(|_| anyhow!("loopback thread panicked"))??;
        assert!(result?.unwrap_err().to_string().contains("sync owner or credentials changed"));
        Ok(count)
    })?;
    assert_eq!(requests,0,"revoked history sent capabilities with captured token");
    fixture.store.local_history(None)?;
    Ok(())
}
