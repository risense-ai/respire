#![cfg(test)]

use super::*;
use crate::{
    auth::RuntimeLibrary,
    transport::local::{PreviewBinding, PreviewUpgrade},
};
use std::collections::BTreeMap;

fn upgrade(path: &Path, keys: &crate::SessionKeys, id: &str) -> Result<()> {
    let store = LocalStore::open(path)?;
    let entry = serde_json::from_value(json!({
        "id":id, "kind":"Context", "tags":[], "title":id, "content":"legacy pending",
        "user":"alice", "computer":"fixture", "project":"", "parent_id":"", "emotion":0,
        "importance":"important", "created_at":"2026-01-01T00:00:00Z", "updated_at":"2026-01-01T00:00:00Z"
    }))?;
    let blob = crate::MemoryEngine::seal_for_indexing(keys, &entry, "alice")?;
    assert!(store.put_inner(&blob, true)?);
    drop(store);
    LocalStore::upgrade_preview(
        path,
        |_| {
            Ok(PreviewUpgrade {
                keys,
                backup_budget: u64::MAX,
                binding: PreviewBinding::Device,
                uncaptured: &[],
            })
        },
        crate::migration::convert_v1_memory_receipts,
    )?
    .context("not converted")?;
    Ok(())
}

fn selected<T>(
    profile: &Path,
    lock: &LibraryLock,
    parent: &LocalStore,
    published: &RuntimeRequestScope,
    run: impl FnOnce(&Selection<'_>) -> Result<T>,
) -> Result<T> {
    auth::with_runtime_library(profile, |_, _, library| {
        library.with_selected_local_store(lock, parent, |store, scope| {
            run(&Selection {
                ownership: lock,
                store,
                selected: scope,
                published,
            })
        })
    })?
    .context("no local authority")?
}

fn activate(profile: &Path, lock: &LibraryLock, id: &str) -> Result<()> {
    auth::with_runtime_library(profile, |_, _, library| {
        library
            .patch_device_space(
                lock,
                id,
                auth::DeviceSpacePatch {
                    name: None,
                    active: Some(true),
                },
                || true,
            )?
            .context("missing child")?;
        Ok(())
    })?
    .context("no local authority")?
}

#[test]
fn migrated_active_child_binding_reopens_and_fences_late_work() -> Result<()> {
    let isolate = crate::test_lock::Isolate::new()?;
    let _reset = Reset;
    let profile = isolate.path().canonicalize()?;
    #[cfg(windows)]
    let profile =
        respire_spawn::owner_credential::LocalSpaceNamespace::make_fixture_installation(&profile)?;
    std::env::set_var("RSRS_DATA_DIR", &profile);
    let lock = LibraryLock::try_acquire(&profile)?;
    let keys = crate::SessionKeys::from_urk([42; 32])?;
    let legacy = RuntimeLibrary::legacy(&keys, "alice", &profile);
    let create = |name: &str| -> Result<String> {
        Ok(legacy
            .create_device_space(&lock, name.into(), || true, || true)?
            .into_legacy_alias()
            .0)
    };
    let alpha = create("alpha")?;
    let beta = create("beta")?;
    legacy
        .patch_device_space(
            &lock,
            &beta,
            auth::DeviceSpacePatch {
                name: None,
                active: Some(true),
            },
            || true,
        )?
        .context("missing beta")?;
    let aliases = BTreeMap::from([
        (alpha.clone(), "alpha".into()),
        (beta.clone(), "beta".into()),
    ]);
    let path = service::database_path(&profile)?;
    let child = |id: &str| {
        profile
            .join(".respire-local-spaces-v1")
            .join(id)
            .join("onememory.db")
    };
    for (db, id) in [
        (&path, "parent"),
        (&child(&alpha), "alpha"),
        (&child(&beta), "beta"),
    ] {
        upgrade(db, &keys, id)?;
    }
    let parent = LocalStore::open_preview(&path)?;
    let generation = Uuid::new_v4();
    legacy.publish_upgraded_parent(&lock, &parent, generation, &aliases, Some(&beta), None)?;
    let published = publication();
    let server = server()?;
    login(&profile, "alice", &server)?;
    selected(&profile, &lock, &parent, &published, |s| {
        assert_eq!(s.selected.space, beta);
        assert!(s.store.outgoing()?.is_empty());
        assert!(s.admit_worker().is_err());
        Ok(())
    })?;
    activate(&profile, &lock, &alpha)?;
    // A reply to alpha cannot publish into beta after a switch.
    let heads = selected(&profile, &lock, &parent, &published, |s| {
        pull(&server, s, || Ok(()))
    })?;
    activate(&profile, &lock, &beta)?;
    assert!(selected(&profile, &lock, &parent, &published, |s| heads.publish(s)).is_err());
    activate(&profile, &lock, &alpha)?;
    let worker = selected(&profile, &lock, &parent, &published, |s| {
        assert_eq!(s.selected.space, alpha);
        assert_eq!(s.selected.generation, generation.to_string());
        let heads = pull(&server, s, || {
            service::local_memory::update(s.store, "alpha", |e| {
                e.content = "during initial pull".into();
                Ok(())
            })?
            .context("missing alpha")?;
            assert!(s.store.outgoing()?.is_empty());
            Ok(())
        })?;
        assert_eq!(heads.publish(s)?, 1);
        assert_eq!(s.store.sync_counts()?.0, 1);
        s.admit_worker()
    })?;
    drop(parent);
    drop(lock);
    let lock = LibraryLock::try_acquire(&profile)?;
    let parent = LocalStore::open_preview(&path)?;
    RuntimeLibrary::open_local_parent(&lock, &parent)?;
    selected(&profile, &lock, &parent, &published, |s| {
        assert!(s.begin_binding(&digest(b"alice"))?.is_none());
        assert_eq!(s.store.sync_counts()?.0, 1);
        worker.apply(s, |store| store.meta_set("receipt", "current"))?;
        let failure = worker
            .apply::<()>(s, |_| anyhow::bail!("synthetic application failure"))
            .unwrap_err();
        assert!(!failure.is::<ScopeChanged>());
        let changed = RuntimeRequestScope {
            generation: 2,
            ..published.clone()
        };
        assert!(worker
            .apply(
                &Selection {
                    published: &changed,
                    ..*s
                },
                |_| Ok(())
            )
            .is_err());
        assert_eq!(s.store.meta_get("receipt")?.as_deref(), Some("current"));
        Ok(())
    })?;
    activate(&profile, &lock, &beta)?;
    selected(&profile, &lock, &parent, &published, |s| {
        assert!(worker.validate_send(s).is_err());
        assert!(worker
            .apply(s, |store| store.meta_set("receipt", "wrong"))
            .is_err());
        assert!(s.store.meta_get("receipt")?.is_none());
        assert!(s.store.outgoing()?.is_empty());
        Ok(())
    })?;
    activate(&profile, &lock, &alpha)?;
    login(&profile, "bob", &server)?;
    selected(&profile, &lock, &parent, &published, |s| {
        assert!(worker.validate_send(s).is_err());
        assert!(worker.apply(s, |_| Ok(())).is_err());
        assert!(worker.expired(s).is_err());
        assert_eq!(s.store.sync_counts()?.0, 1);
        assert_eq!(
            s.store.read_record("alpha")?.unwrap().payload.content,
            "during initial pull"
        );
        Ok(())
    })?;
    assert!(auth::runtime_session_epoch().is_some());
    assert!(parent.outgoing()?.is_empty());
    for db in [&path, &child(&alpha), &child(&beta)] {
        let connection =
            rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let retained: i64 = connection.query_row(
            "SELECT count(*) FROM sync_outbox WHERE state='device_pending'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(retained, 1, "original device history remains ineligible");
    }
    std::fs::write(profile.join("session.json"), b"{")?;
    selected(&profile, &lock, &parent, &published, |s| {
        let failure = worker
            .before_send(s)
            .err()
            .context("corrupt session admitted a sender")?;
        assert!(failure.is::<ScopeChanged>());
        assert_eq!(s.selected.owner, "alice");
        assert_eq!(
            s.store.read_record("alpha")?.unwrap().payload.content,
            "during initial pull"
        );
        Ok(())
    })?;
    login(&profile, "alice", &server)?;
    selected(&profile, &lock, &parent, &published, |s| {
        let binding = BoundSync::open(s.store)?;
        let before = s.store.local_history(None)?;
        s.store.meta_set("snapshot_sync_quarantine_v1",
            r#"{"snapshot":"synthetic-child","before_restore":"private-copy"}"#)?;
        let failure = binding.local(|| s.store.reset_sync_snapshot(&binding.keys))
            .expect_err("quarantined child reset must be refused");
        assert!(failure.to_string().contains("quarantined"));
        assert!(BoundSync::open(s.store).is_err());
        assert_eq!(s.store.local_history(None)?, before);
        Ok(())
    })?;
    Ok(())
}
