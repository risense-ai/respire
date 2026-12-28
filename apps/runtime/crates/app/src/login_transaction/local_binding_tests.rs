#![cfg(test)]

use super::*;
use respire_protocol::credentials::CREDENTIAL_SCHEMA_V;
use serde_json::json;
use std::path::Path;

#[path = "local_binding_device_tests.rs"]
mod device;

struct Reset;
impl Drop for Reset {
    fn drop(&mut self) {
        auth::clear_runtime_session().unwrap();
    }
}

use tiny_http::{Response, Server};

fn server() -> Result<Server> {
    Server::http("127.0.0.1:0").map_err(|err| anyhow::anyhow!(err.to_string()))
}

fn receive(server: &Server, path: &str) -> Result<tiny_http::Request> {
    let request = server
        .recv_timeout(Duration::from_secs(5))?
        .context("no loopback request")?;
    assert!(request.url().starts_with(path));
    Ok(request)
}

fn pull(
    server: &Server,
    selected: &Selection<'_>,
    edit: impl FnOnce() -> Result<()>,
) -> Result<PulledHeads> {
    let pending = selected.begin_binding(&digest(b"alice"))?.context("missing initial pull")?;
    std::thread::scope(|threads| {
        let worker = threads.spawn(move || pending.pull(|| Ok(())));
        receive(server, "/sync/capabilities")?.respond(Response::empty(404))?;
        let request = receive(server, "/pull")?;
        edit()?;
        request.respond(Response::from_string(
            json!({"blobs":[],"total":0}).to_string(),
        ))?;
        worker.join().unwrap()
    })
}

fn login(profile: &Path, user: &str, server: &Server) -> Result<crate::memory::SessionKeys> {
    let (credential, urk, salt, wrapped, nonce) = auth::new_vault_v4()?;
    let path = auth::write_session_json(&json!({
        "user":user, "addr":format!("http://{}", server.server_addr()), "token":Uuid::new_v4().to_string(),
        "vault_version":4, "kdf_salt":salt, "wrapped_urk":wrapped, "urk_nonce":nonce,
    }))?;
    let mut input = json!({
        "schema_version": CREDENTIAL_SCHEMA_V, "profile": profile,
        "session_sha256": digest(&std::fs::read(path)?),
        "instance_id": Uuid::new_v4().to_string(), "generation": 1,
    });
    input["super_password"] = json!(credential);
    auth::supply_runtime_session(serde_json::from_value(input)?)?;
    crate::memory::SessionKeys::from_urk(urk)
}

fn setup(profile: &Path, space: &str) -> Result<(LocalStore, StoreScope)> {
    let path = profile.join(format!("{space}.db"));
    let store = LocalStore::create_preview(&path)?;
    let scope = StoreScope {
        installation: profile.to_owned(),
        profile: profile.to_owned(),
        database: path.canonicalize()?,
        generation: Uuid::new_v4().to_string(),
        space: space.into(),
        owner: "alice".into(),
    };
    store.install_store_scope(&scope, None)?;
    let entry = serde_json::from_value(json!({
        "id":"one", "kind":"Context", "tags":[], "title":space, "content":"before",
        "user":"author", "computer":"fixture", "project":"", "parent_id":"", "emotion":0,
        "importance":"important", "created_at":"2026-01-01T00:00:00Z", "updated_at":"2026-01-01T00:00:00Z"
    }))?;
    service::local_memory::create(&store, &entry, || true)?;
    Ok((store, scope))
}

fn publication() -> RuntimeRequestScope {
    RuntimeRequestScope {
        account_id: digest(b"alice"),
        instance_id: Uuid::new_v4().to_string(),
        generation: 1,
    }
}

#[test]
fn restore_quarantine_fences_already_admitted_workers_and_senders() -> Result<()> {
    let root = crate::test_lock::Isolate::new()?;
    let _reset = Reset;
    let server = server()?;
    let profile = root.path().canonicalize()?;
    let lock = LibraryLock::try_acquire(&profile)?;
    let store = service::create_local_library(&lock)?;
    let scope = auth::RuntimeLibrary::open_local_parent(&lock, &store)?;
    let mut published = publication();
    published.account_id = digest(scope.owner.as_bytes());
    let selected = Selection { ownership: &lock, store: &store, selected: &scope, published: &published };
    login(&profile, "alice", &server)?;
    pull(&server, &selected, || Ok(()))?.publish(&selected)?;
    let worker = selected.admit_worker()?;
    let remote = BoundSync::open(&store)?;
    worker.validate_send(&selected)?;
    remote.local(|| Ok(()))?;
    store.meta_set("snapshot_sync_quarantine_v1", r#"{"snapshot":"synthetic-archive","before_restore":"private-copy"}"#)?;
    let rejected = |result: Result<()>| -> Result<()> {
        let error = result.err().context("quarantined callback was allowed")?;
        ensure!(error.to_string().contains("quarantined"), "unexpected rejection: {error}");
        Ok(())
    };
    rejected(worker.validate_send(&selected))?;
    rejected(worker.before_send(&selected).map(|_| ()))?;
    rejected(worker.sync_local(&selected, |_| panic!("stale local sync ran")))?;
    rejected(worker.apply(&selected, |_| panic!("stale receipt applied")))?;
    rejected(remote.local(|| panic!("stale background callback ran")))?;
    rejected(selected.admit_worker().map(|_| ()))?;
    let reopened = LocalStore::open_existing(&scope.database)?;
    rejected(BoundSync::open(&reopened).map(|_| ()))?;
    Ok(())
}

#[test]
fn explicit_pull_rechecks_journal_selection_and_publication_before_capture() -> Result<()> {
    let root = crate::test_lock::Isolate::new()?;
    let _reset = Reset;
    let server = server()?;
    let profile = root.path().canonicalize()?;
    let lock = LibraryLock::try_acquire(&profile)?;
    let (alpha, scope) = setup(&profile, "alpha")?;
    let (beta, other) = setup(&profile, "beta")?;
    let published = publication();
    let selected = Selection {
        ownership: &lock,
        store: &alpha,
        selected: &scope,
        published: &published,
    };
    let switched = Selection {
        store: &beta,
        selected: &other,
        ..selected
    };
    assert!(selected.begin_binding(&digest(b"alice")).is_err());
    login(&profile, "alice", &server)?;
    assert!(selected.admit_worker().is_err());
    let initial = selected.begin_binding(&digest(b"alice"))?.unwrap();
    std::thread::scope(|threads| -> Result<()> {
        let worker = threads.spawn(move || initial.pull(|| Ok(())));
        receive(&server, "/sync/capabilities")?.respond(Response::from_string(
            json!({
                "protocols":[2],"epoch":"epoch","push_items":100,"push_bytes":1048576
            })
            .to_string(),
        ))?;
        receive(&server,"/v2/snapshot")?.respond(Response::from_string(json!({
            "epoch":"epoch","until":1,"cursor":0,"has_more":true,"changes":[],"total":1,"alive":1
        }).to_string()))?;
        assert!(worker.join().unwrap().is_err());
        Ok(())
    })?;
    let fetch = || pull(&server, &selected, || Ok(()));
    assert!(fetch()?.publish(&switched).is_err());
    let stale = RuntimeRequestScope {
        generation: 2,
        ..published.clone()
    };
    assert!(fetch()?
        .publish(&Selection {
            published: &stale,
            ..selected
        })
        .is_err());
    let pending = fetch()?;
    let journal = super::super::recovery_path();
    std::fs::write(
        &journal,
        serde_json::to_vec(&super::super::Journal {
            schema_version: 2,
            active: Some(super::super::Recovery::default()),
            operations: vec![],
        })?,
    )?;
    assert!(pending.publish(&selected).is_err());
    assert!(selected.begin_binding(&digest(b"alice")).is_err());
    std::fs::write(&journal, b"{")?;
    assert!(selected.begin_binding(&digest(b"alice")).is_err());
    std::fs::remove_file(&journal)?;
    let pending = pull(&server, &selected, || {
        assert_eq!(alpha.sync_counts()?.0, 0);
        let writer = LocalStore::open_existing(&scope.database)?;
        service::local_memory::update(&writer, "one", |e| {
            e.content = "during pull".into();
            Ok(())
        })?
        .unwrap();
        Ok(())
    })?;
    assert_eq!(pending.publish(&selected)?, 1);
    assert!(selected.begin_binding(&digest(b"alice"))?.is_none());
    assert_eq!(beta.sync_counts()?.0, 0);
    assert!(switched.admit_worker().is_err());
    let reopened = LocalStore::open_existing(&scope.database)?;
    let restarted = Selection {
        store: &reopened,
        ..selected
    };
    assert!(restarted.begin_binding(&digest(b"alice"))?.is_none());
    assert_eq!(reopened.sync_counts()?.0, 1);
    assert_eq!(
        service::local_memory::read(&reopened, "one")?
            .unwrap()
            .content,
        "during pull"
    );
    Ok(())
}

#[test]
fn stale_upload_cannot_apply_retarget_or_expire_a_new_login() -> Result<()> {
    let root = crate::test_lock::Isolate::new()?;
    let _reset = Reset;
    let server = server()?;
    let profile = root.path().canonicalize()?;
    let lock = LibraryLock::try_acquire(&profile)?;
    let (store, scope) = setup(&profile, "alpha")?;
    let published = publication();
    let selected = Selection {
        ownership: &lock,
        store: &store,
        selected: &scope,
        published: &published,
    };
    let keys = login(&profile, "alice", &server)?;
    pull(&server, &selected, || Ok(()))?.publish(&selected)?;
    let worker = selected.admit_worker()?;
    worker.apply(&selected, |s| s.meta_set("receipt", "current"))?;
    let reject = |worker: &Worker, current: &Selection<'_>| -> Result<()> {
        assert!(worker.before_send(current).is_err());
        assert!(worker
            .apply(current, |s| s.meta_set("receipt", "stale"))
            .is_err());
        assert_eq!(store.meta_get("receipt")?.as_deref(), Some("current"));
        assert!(service::local_memory::read(&store, "one")?.is_some());
        assert_eq!(store.sync_counts()?.0, 1);
        Ok(())
    };
    let changed = RuntimeRequestScope {
        generation: 2,
        ..published.clone()
    };
    reject(
        &worker,
        &Selection {
            published: &changed,
            ..selected
        },
    )?;
    let replacement = publication();
    reject(
        &worker,
        &Selection {
            published: &replacement,
            ..selected
        },
    )?;
    let mut stale = scope.clone();
    stale.generation = Uuid::new_v4().to_string();
    reject(
        &worker,
        &Selection {
            selected: &stale,
            ..selected
        },
    )?;
    let journal = super::super::auth_journal_lock()?;
    reject(&worker, &selected)?;
    drop(journal);
    let remote = worker.before_send(&selected)?;
    let blob = crate::MemoryEngine::seal_record(&keys, store.read_record("one")?.unwrap())?;
    std::thread::scope(|threads| -> Result<()> {
        let upload = threads.spawn(move || remote.put(&blob));
        let request = receive(&server, "/push")?;
        login(&profile, "bob", &server)?;
        request.respond(Response::empty(401))?;
        assert!(upload.join().unwrap().is_err());
        assert!(!service::readonly_mode());
        Ok(())
    })?;
    reject(&worker, &selected)?;
    assert!(worker.expired(&selected).is_err());
    assert!(auth::runtime_session_epoch().is_some());
    for expire in [true, false] {
        let keys = login(&profile, "alice", &server)?;
        reject(&worker, &selected)?;
        let current = selected.admit_worker()?;
        let remote = current.before_send(&selected)?;
        let blob = crate::MemoryEngine::seal_record(&keys, store.read_record("one")?.unwrap())?;
        std::thread::scope(|threads| -> Result<()> {
            let upload = threads.spawn(move || remote.put(&blob));
            let request = receive(&server, "/push")?;
            if expire {
                current.expired(&selected)?;
            } else {
                auth::logout(false)?;
            }
            request.respond(Response::from_string(json!({"replaced":true}).to_string()))?;
            assert!(upload.join().unwrap()?);
            reject(&current, &selected)
        })?;
    }
    service::local_memory::update(&store, "one", |entry| {
        entry.content = "signed out".into();
        Ok(())
    })?
    .unwrap();
    assert_eq!(store.sync_counts()?.0, 2);
    Ok(())
}

#[test]
fn complete_v2_snapshot_checks_every_page_for_collisions() -> Result<()> {
    let root = crate::test_lock::Isolate::new()?;
    let _reset = Reset;
    let server = server()?;
    let profile = root.path().canonicalize()?;
    let lock = LibraryLock::try_acquire(&profile)?;
    let (store, scope) = setup(&profile, "alpha")?;
    let published = publication();
    let selected = Selection {
        ownership: &lock,
        store: &store,
        selected: &scope,
        published: &published,
    };
    let keys = login(&profile, "alice", &server)?;
    for collision in [true, false] {
        let initial = selected.begin_binding(&digest(b"alice"))?.unwrap();
        let heads =
            std::thread::scope(|threads| -> Result<PulledHeads> {
                let worker = threads.spawn(move || initial.pull(|| Ok(())));
                receive(&server, "/sync/capabilities")?.respond(Response::from_string(
                    json!({
                        "protocols":[2],"epoch":"test","push_items":100,"push_bytes":1048576
                    })
                    .to_string(),
                ))?;
                for rev in [1, 2] {
                    let request = receive(&server, "/v2/snapshot")?;
                    if rev == 2 {
                        assert!(request.url().contains("until=2"));
                    }
                    let mut record = store.read_record("one")?.unwrap();
                    if rev == 1 || !collision {
                        record.id = format!("remote-{rev}");
                    }
                    let blob = crate::MemoryEngine::seal_record(&keys, record)?;
                    request.respond(Response::from_string(json!({
                    "epoch":"test","until":2,"cursor":rev,"has_more":rev==1,"total":2,"alive":2,
                    "changes":[{"rev":rev,"status":"applied","op_id":null,"blob":blob}]
                }).to_string()))?;
                }
                worker.join().unwrap()
            })?;
        if collision {
            assert!(heads.publish(&selected).is_err());
            assert!(selected.admit_worker().is_err());
            assert_eq!(store.sync_counts()?.0, 0);
        } else {
            assert_eq!(heads.publish(&selected)?, 1);
            assert_eq!(store.sync_counts()?.0, 1);
        }
    }
    Ok(())
}

#[test]
fn fresh_parent_binding_survives_expiry_and_rejects_a_different_account() -> Result<()> {
    let root = crate::test_lock::Isolate::new()?;
    let _reset = Reset;
    let server = server()?;
    let profile = root.path().canonicalize()?;
    let lock = LibraryLock::try_acquire(&profile)?;
    let store = service::create_local_library(&lock)?;
    let scope = auth::RuntimeLibrary::open_local_parent(&lock, &store)?;
    let mut published = publication();
    published.account_id = digest(scope.owner.as_bytes());
    let selected = Selection { ownership: &lock, store: &store, selected: &scope, published: &published };
    let entry = serde_json::from_value(json!({
        "id":"single", "title":"first", "kind":"Context", "content":"offline", "tags":[],
        "user":"author", "computer":"fixture", "project":"", "parent_id":"", "emotion":0,
        "importance":"important", "created_at":"2026-01-01T00:00:00Z", "updated_at":"2026-01-01T00:00:00Z"
    }))?;
    service::local_memory::create(&store, &entry, || true)?;
    login(&profile, "alice", &server)?;
    assert_eq!(auth::sync_readiness(&profile)?, "unbound");
    assert!(BoundSync::open(&store).is_err());
    assert!(selected.begin_binding(&digest(b"bob")).is_err());
    assert_eq!(pull(&server, &selected, || Ok(()))?.publish(&selected)?, 1);
    assert_eq!(auth::sync_readiness(&profile)?, "ready");
    assert!(selected.begin_binding(&digest(b"bob")).is_err());
    assert!(selected.begin_binding(&digest(b"alice"))?.is_none());
    let remote = BoundSync::open(&store)?;
    let worker = selected.admit_worker()?;
    worker.sync_local(&selected, |_| Ok(()))?;
    worker.expired(&selected)?;
    assert!(remote.local(|| Ok(())).is_err());
    assert_eq!(auth::sync_readiness(&profile)?, "locked");
    service::local_memory::update(&store, "single", |entry| {
        entry.content = "after expiry".into();
        Ok(())
    })?.context("missing offline edit")?;
    login(&profile, "bob", &server)?;
    assert_eq!(auth::sync_readiness(&profile)?, "locked");
    assert!(selected.begin_binding(&digest(b"alice")).is_err());
    assert!(BoundSync::open(&store).is_err());
    assert_eq!(store.sync_counts()?.0, 2);
    assert_eq!(service::local_memory::read(&store, "single")?.unwrap().content, "after expiry");
    Ok(())
}
