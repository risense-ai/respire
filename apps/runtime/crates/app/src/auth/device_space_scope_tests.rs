#![cfg(test)]

use super::*;
use crate::auth::{with_runtime_library, DeviceSpacePatch, VAULT_LOADS};
use crate::transport::local::{PreviewBinding, PreviewUpgrade};
use crate::{MemoryEngine, MemoryEntry, MemoryTransport, SessionKeys};
use std::{fs, path::PathBuf};

fn isolated() -> Result<(crate::test_lock::Isolate, PathBuf)> {
    let isolate = crate::test_lock::Isolate::new()?;
    let root = isolate.path().canonicalize()?;
    #[cfg(windows)]
    let root = LocalSpaceNamespace::make_fixture_installation(&root)?;
    std::env::set_var("RSRS_DATA_DIR", &root);
    VAULT_LOADS.set(0);
    Ok((isolate, root))
}

fn entry(id: &str, owner: &str) -> Result<MemoryEntry> {
    Ok(serde_json::from_value(serde_json::json!({
        "id":id,"kind":"Context","tags":[],"title":id,"content":"offline child",
        "user":owner,"computer":"fixture","project":"","parent_id":"","emotion":0,
        "importance":"important","created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:00:00Z"
    }))?)
}

fn create(
    lib: &RuntimeLibrary<'_>,
    lock: &LibraryLock,
    alias: &str,
    active: bool,
) -> Result<String> {
    let (id, _) = lib
        .create_device_space(lock, "original".into(), || true, || true)?
        .into_legacy_alias();
    lib.patch_device_space(
        lock,
        &id,
        DeviceSpacePatch {
            name: Some(alias.into()),
            active: Some(active),
        },
        || true,
    )?
    .context("missing child")?;
    Ok(id)
}

#[test]
fn offline_restart_validates_selection_and_both_receipts() -> Result<()> {
    let (_isolate, root) = isolated()?;
    let lock = LibraryLock::try_acquire(&root)?;
    let path = service::database_path(&root)?;
    assert!(!RuntimeLibrary::has_local_parent(&root)?);
    let store = LocalStore::create_preview(&path)?;
    let scope = RuntimeLibrary::initialize_local_parent(&lock, &store)?;
    assert!(RuntimeLibrary::initialize_local_parent(&lock, &store).is_err());
    let id = with_runtime_library(&root, |owner, epoch, lib| -> Result<_> {
        assert_eq!(owner, "local");
        assert_eq!(epoch.to_string(), scope.generation);
        assert!(lib.legacy_keys().is_err());
        let id = create(&lib, &lock, "renamed", true)?;
        lib.with_device_space_store(
            &lock,
            &id,
            || true,
            |child| service::local_memory::create(child, &entry("child", owner)?, || true),
        )?
        .context("missing child")??;
        Ok(id)
    })?
    .context("no local authority")??;
    drop(store);
    drop(lock);
    let lock = LibraryLock::try_acquire(&root)?;
    let store = LocalStore::open_preview(&path)?;
    assert_eq!(RuntimeLibrary::open_local_parent(&lock, &store)?, scope);
    assert!(service::local_memory::read(&store, "child")?.is_none());
    with_runtime_library(&root, |_, _, lib| -> Result<()> {
        assert_eq!(lib.active_device_space(&lock)?.as_ref(), Some(&id));
        assert_eq!(
            lib.get_device_space(&lock, &id)?
                .unwrap()
                .into_legacy_alias()
                .1,
            "renamed"
        );
        lib.with_device_space_store(
            &lock,
            &id,
            || true,
            |child| -> Result<()> {
                assert_eq!(
                    lib.memory_exact(child, "child")?.unwrap().content,
                    "offline child"
                );
                assert!(child.outgoing()?.is_empty());
                Ok(())
            },
        )?
        .context("missing child")??;
        Ok(())
    })?
    .context("no restarted authority")??;
    let claim = root
        .join(".respire-local-spaces-v1")
        .join(&id)
        .join("owner.receipt");
    let value: serde_json::Value = serde_json::from_slice(&fs::read(&claim)?)?;
    assert_eq!(value["generation"], scope.generation);
    fs::remove_file(claim)?;
    assert!(RuntimeLibrary::open_local_parent(&lock, &store).is_err());
    drop(store);
    fs::rename(&path, root.join("lost.db"))?;
    assert!(RuntimeLibrary::has_local_parent(&root.join("."))?);
    assert!(with_runtime_library(&root, |_, _, _| ()).is_err());
    assert!(!path.try_exists()?);
    assert!(!root.join("session.json").try_exists()?);
    assert_eq!(VAULT_LOADS.get(), 0);
    Ok(())
}

fn upgrade(path: &Path, keys: &SessionKeys, id: &str) -> Result<()> {
    let store = LocalStore::open(path)?;
    let row = MemoryEngine::seal_for_indexing(keys, &entry(id, "alice")?, "alice")?;
    assert!(store.put_inner(&row, true)?);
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
    .context("not upgraded")?;
    Ok(())
}

#[test]
fn promote_two_verified_children_and_keep_history_separate() -> Result<()> {
    let (_isolate, root) = isolated()?;
    let lock = LibraryLock::try_acquire(&root)?;
    let keys = SessionKeys::from_urk([42; 32])?;
    let legacy = RuntimeLibrary::legacy(&keys, "alice", &root);
    let alpha = create(&legacy, &lock, "first", false)?;
    let beta = create(&legacy, &lock, "second", true)?;
    let aliases = BTreeMap::from([
        (alpha.clone(), "first".into()),
        (beta.clone(), "second".into()),
    ]);
    let path = service::database_path(&root)?;
    let child = |id: &str| {
        root.join(".respire-local-spaces-v1")
            .join(id)
            .join("onememory.db")
    };
    let receipt = child(&beta).with_file_name("owner.receipt");
    let original = fs::read(&receipt)?;
    upgrade(&path, &keys, "parent")?;
    upgrade(&child(&alpha), &keys, "alpha")?;
    let store = LocalStore::open_preview(&path)?;
    let generation = Uuid::new_v4();
    let publish =
        || legacy.publish_upgraded_parent(&lock, &store, generation, &aliases, Some(&beta), None);
    assert!(publish().is_err());
    assert!(!RuntimeLibrary::has_local_parent(&root)?);
    upgrade(&child(&beta), &keys, "beta")?;
    let scope = publish()?;
    assert_eq!(publish()?, scope);
    assert_eq!(original, fs::read(&receipt)?);
    drop(keys);
    drop(store);
    drop(lock);
    let lock = LibraryLock::try_acquire(&root)?;
    let store = LocalStore::open_preview(&path)?;
    assert_eq!(RuntimeLibrary::open_local_parent(&lock, &store)?, scope);
    with_runtime_library(&root, |owner, epoch, lib| -> Result<()> {
        assert_eq!((owner, epoch), ("alice", generation));
        assert!(lib.legacy_keys().is_err());
        assert_eq!(lib.active_device_space(&lock)?.as_ref(), Some(&beta));
        assert_eq!(
            lib.list_device_spaces(&lock)?
                .into_iter()
                .map(|s| s.into_legacy_alias())
                .collect::<BTreeMap<_, _>>(),
            aliases
        );
        for (id, expected) in [(&alpha, "alpha"), (&beta, "beta")] {
            lib.with_device_space_store(
                &lock,
                id,
                || true,
                |store| -> Result<()> {
                    assert_eq!(store.all(false)?.len(), 1);
                    assert_eq!(lib.memory_exact(store, expected)?.unwrap().title, expected);
                    assert!(store.outgoing()?.is_empty());
                    Ok(())
                },
            )?
            .context("child unavailable")??;
        }
        Ok(())
    })?
    .context("parent unavailable")??;
    for db in [&path, &child(&alpha), &child(&beta)] {
        let state: String =
            rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?
                .query_row("SELECT state FROM sync_outbox", [], |row| row.get(0))?;
        assert_eq!(state, "device_pending");
    }
    fs::write(receipt, b"invalid")?;
    assert!(RuntimeLibrary::open_local_parent(&lock, &store).is_err());
    assert_eq!(VAULT_LOADS.get(), 0);
    Ok(())
}

#[test]
fn changed_database_owner_and_lost_selection_refuse_admission() -> Result<()> {
    let (_isolate, root) = isolated()?;
    let lock = LibraryLock::try_acquire(&root)?;
    let other = tempfile::tempdir()?;
    let wrong = LibraryLock::try_acquire(other.path())?;
    let path = service::database_path(&root)?;
    let store = LocalStore::create_preview(&path)?;
    assert!(RuntimeLibrary::initialize_local_parent(&wrong, &store).is_err());
    let scope = RuntimeLibrary::initialize_local_parent(&lock, &store)?;
    assert!(RuntimeLibrary::open_local_parent(&wrong, &store).is_err());
    let area = LocalSpaceNamespace::open_existing(&root)?.unwrap();
    let slot = slot(&root)?;
    let record = area.state_record(&slot)?.unwrap();
    let mut parent: LocalParent = serde_json::from_slice(&record)?;
    parent.scope.owner = "different".into();
    area.replace_state_record(&slot, &serde_json::to_vec(&parent)?, || Ok(()))?;
    assert!(with_runtime_library(&root, |_, _, _| ()).is_err());
    area.replace_state_record(&slot, &record, || Ok(()))?;
    assert_eq!(RuntimeLibrary::open_local_parent(&lock, &store)?, scope);
    drop(store);
    let saved = root.join("saved.db");
    fs::rename(&path, &saved)?;
    let replacement = LocalStore::create_preview(&path)?;
    assert!(RuntimeLibrary::open_local_parent(&lock, &replacement).is_err());
    assert!(with_runtime_library(&root, |_, _, _| ()).is_err());
    drop(replacement);
    fs::rename(&path, root.join("replacement.db"))?;
    fs::rename(saved, &path)?;
    let store = LocalStore::open_preview(&path)?;
    assert_eq!(RuntimeLibrary::open_local_parent(&lock, &store)?, scope);
    for entry in fs::read_dir(root.join(".respire-local-spaces-v1"))? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("state-") && name != format!("state-{slot}") {
            fs::remove_file(entry.path())?;
        }
    }
    assert!(RuntimeLibrary::has_local_parent(&root)?);
    assert!(RuntimeLibrary::open_local_parent(&lock, &store).is_err());
    assert!(with_runtime_library(&root, |_, _, _| ()).is_err());
    Ok(())
}

#[test]
fn scoped_callbacks_do_not_require_database_staging() -> Result<()> {
    const CHILD: &str = "RSRS_TEST_SCOPED_NO_STAGING";
    const TEST: &str = "auth::runtime_library::local_scope::tests::scoped_callbacks_do_not_require_database_staging";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe()?)
            .args(["--exact", TEST, "--nocapture", "--test-threads=1"])
            .env(CHILD, "1")
            .output()?;
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        assert!(String::from_utf8(output.stdout)?.contains("1 passed"));
        return Ok(());
    }
    let (_isolate, root) = isolated()?;
    let lock = LibraryLock::try_acquire(&root)?;
    let store = LocalStore::create_preview(&service::database_path(&root)?)?;
    let scope = RuntimeLibrary::initialize_local_parent(&lock, &store)?;
    let id = with_runtime_library(&root, |_, _, lib| create(&lib, &lock, "warm", false))?
        .context("missing local parent")??;
    // Admission and creation have completed. Ordinary callbacks need only the
    // owned library directory, even when system temporary storage is unavailable.
    let blocked = root.join("not-a-temporary-directory");
    fs::write(&blocked, b"owned fixture")?;
    for key in ["TEMP", "TMP", "TMPDIR"] {
        std::env::set_var(key, &blocked);
    }
    assert!(tempfile::tempdir().is_err(), "temporary-storage failure control inactive");
    let parent = RuntimeLibrary::with_local_sync_store(&root, true, |db, owner| {
        service::local_memory::create(db, &entry("warm-parent", &owner.owner)?, || true)?;
        Ok(())
    });
    let child = with_runtime_library(&root, |owner, _, lib| -> Result<()> {
        lib.with_device_space_store(&lock, &id, || true, |db| -> Result<()> {
            service::local_memory::create(db, &entry("warm-child", owner)?, || true)?;
            Ok(())
        })?.context("missing child")?
    });
    parent?;
    child?.context("missing local parent")??;
    assert_eq!(store.read_record("warm-parent")?.context("lost parent write")?.user, scope.owner);
    with_runtime_library(&root, |_, _, lib| -> Result<()> {
        lib.with_device_space_store(&lock, &id, || true, |db| -> Result<()> {
            assert_eq!(db.read_record("warm-child")?.context("lost child write")?.user, scope.owner);
            Ok(())
        })?.context("missing child")??;
        lib.patch_device_space(&lock, &id,
            DeviceSpacePatch { name: None, active: Some(true) }, || true)?
            .context("missing selected child")?;
        Ok(())
    })?.context("missing local parent")??;
    RuntimeLibrary::with_local_sync_store(&root, true, |db, owner| {
        service::local_memory::create(db, &entry("sync-child", &owner.owner)?, || true)?;
        Ok(())
    })?;
    RuntimeLibrary::with_local_sync_store(&root, false, |db, _| {
        assert!(db.read_record("sync-child")?.is_some());
        Ok(())
    })?;
    assert!(store.read_record("sync-child")?.is_none());
    Ok(())
}

#[test]
fn copied_local_receipt_does_not_admit_legacy_header() -> Result<()> {
    let (_isolate, root) = isolated()?;
    let lock = LibraryLock::try_acquire(&root)?;
    let path = service::database_path(&root)?;
    let store = LocalStore::create_preview(&path)?;
    let scope = RuntimeLibrary::initialize_local_parent(&lock, &store)?;
    let metadata = {
        let db = rusqlite::Connection::open(&path)?;
        let mut query = db.prepare("SELECT key,value FROM meta")?;
        let rows = query.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows
    };
    drop(store);
    fs::rename(&path, root.join("verified-original.db"))?;
    drop(LocalStore::open(&path)?);
    {
        let db = rusqlite::Connection::open(&path)?;
        assert_eq!(db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?, 1);
        db.execute_batch("ALTER TABLE memories ADD COLUMN payload_user TEXT")?;
        for (key, value) in metadata {
            db.execute("INSERT OR REPLACE INTO meta(key,value) VALUES(?1,?2)", [key, value])?;
        }
    }
    let legacy = LocalStore::open_existing(&path)?;
    assert!(legacy.has_structured_records()?, "partial-column control inactive");
    assert_eq!(legacy.verified_store_owner(&scope)?, scope.owner);
    drop(legacy);
    let reached = std::cell::Cell::new(false);
    let result = RuntimeLibrary::with_local_sync_store(&root, true, |_, _| {
        reached.set(true);
        Ok(())
    });
    assert!(result.is_err(), "legacy header admitted by a copied local receipt");
    assert!(!reached.get());
    Ok(())
}

#[test]
fn failed_parent_receipt_publication_allows_explicit_creation_retry() -> Result<()> {
    let (_isolate, root) = isolated()?;
    let lock = LibraryLock::try_acquire(&root)?;
    drop(LocalSpaceNamespace::open(&root)?);
    let blocked = root.join(".respire-local-spaces-v1")
        .join(format!(".state-{}.pending", slot(&root)?));
    fs::create_dir(&blocked)?;
    let failed = service::create_local_library(&lock);
    assert!(failed.is_err(), "invalid pending state path must refuse publication");
    assert!(!RuntimeLibrary::has_local_parent(&root)?);
    assert!(RuntimeLibrary::local_profile_owner(&root)?.is_none());
    fs::remove_dir(&blocked)?;
    let store = service::create_local_library(&lock)?;
    let scope = RuntimeLibrary::open_local_parent(&lock, &store)?;
    assert_eq!(store.local_owner()?, "local");
    assert_eq!(store.verified_store_owner(&scope)?, "local");
    assert!(store.all(true)?.is_empty());
    assert!(!root.join("session.json").exists());
    Ok(())
}

#[test]
fn failed_child_scope_installation_never_publishes_a_visible_child() -> Result<()> {
    let (_isolate, root) = isolated()?;
    let lock = LibraryLock::try_acquire(&root)?;
    let _store = service::create_local_library(&lock)?;
    with_runtime_library(&root, |_, _, library| -> Result<()> {
        assert!(library.list_device_spaces(&lock)?.is_empty());
        let created = library.create_device_space(&lock, "failed child".into(), || true, || {
            // Fault the actual identity check after creation captured the ID.
            // The admission callback runs before the native directory rename.
            let pending = root.join(".respire-local-spaces-v1/.pending");
            let changed = (|| -> Result<()> {
                let path = fs::read_dir(&pending)?.collect::<std::io::Result<Vec<_>>>()?
                    .into_iter().map(|entry| entry.path().join("onememory.db"))
                    .find(|path| path.is_file()).context("staged child missing")?;
                let db = rusqlite::Connection::open(path)?;
                assert_eq!(db.execute("UPDATE meta SET value=?1 WHERE key='witness_library_id_v1'",
                    [Uuid::new_v4().to_string()])?, 1);
                Ok(())
            })();
            assert!(changed.is_ok(), "identity fault setup failed: {changed:?}");
            true
        });
        assert!(created.is_err());
        assert!(library.list_device_spaces(&lock)?.is_empty(),
            "failed creation left a visible child without a usable store scope");
        Ok(())
    })?.context("local authority missing")??;
    Ok(())
}

#[test]
fn selected_child_sync_restores_the_incoming_index_root() -> Result<()> {
    use base64::Engine as _;
    let (_isolate, root) = isolated()?;
    let lock = LibraryLock::try_acquire(&root)?;
    let _store = service::create_local_library(&lock)?;
    with_runtime_library(&root, |_, _, library| create(&library, &lock, "active", true))?
        .context("local library missing")??;
    let incoming = root.join("incoming-index");
    fs::create_dir_all(incoming.join("core-index"))?;
    let bytes = b"synthetic incoming root sentinel";
    let identity = hex::encode(Sha256::digest(bytes));
    fs::write(incoming.join("core-index").join(&identity), bytes)?;
    let locator = base64::engine::general_purpose::STANDARD.encode(format!("rsi1:{identity}"));
    for fail in [false, true] {
        respire_core_sdk::with_index_root(Some(&incoming), || {
            let _: serde_json::Value = respire_core_sdk::execute("capabilities",
                serde_json::json!({"artifact":locator}))?;
            let result = RuntimeLibrary::with_local_sync_store(&root, fail, |_, _| {
                if fail { anyhow::bail!("synthetic callback failure"); }
                Ok(())
            });
            assert_eq!(result.is_err(), fail);
            // Public Core host plumbing must still resolve the opaque locator
            // under the caller's root after both callback outcomes.
            let _: serde_json::Value = respire_core_sdk::execute("capabilities",
                serde_json::json!({"artifact":locator}))?;
            Ok(())
        })?;
    }
    Ok(())
}
