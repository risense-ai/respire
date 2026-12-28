#![cfg(test)]

#[path = "preview_identity_tests.rs"]
mod identity_tests;

use super::*;
use crate::{
    auth::{self, DeviceSpacePatch},
    MemoryEngine, MemoryTransport,
};
use respire_protocol::host_control::HostAuthVaultFactors;
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use std::fs;

struct Fixture {
    root: PathBuf,
    identity: HostAuthIdentity,
    material: HostAuthSessionMaterial,
    aliases: BTreeMap<String, String>,
    active: String,
    uncaptured: BTreeMap<String, Vec<String>>,
    _isolate: crate::test_lock::Isolate,
}
const ADDRESS: &str = "https://fixture.invalid";

#[path = "preview_handoff_rehearsal.rs"]
mod handoff_rehearsal;
fn read(path: &Path) -> Result<Connection> {
    Ok(Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?)
}
fn version(path: &Path) -> Result<i64> {
    Ok(read(path)?.query_row("PRAGMA user_version", [], |r| r.get(0))?)
}
fn queue(path: &Path) -> Result<(String, String)> {
    Ok(
        read(path)?.query_row("SELECT op_id,state FROM sync_outbox", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?,
    )
}
fn seed(path: &Path, keys: &SessionKeys, id: &str) -> Result<()> {
    let stamp = "2026-01-01T00:00:00Z";
    let row = MemoryEngine::seal_for_indexing(
        keys,
        &serde_json::from_value(
            json!({"id":id,"user":"alice","title":id,"kind":"Context","tags":[],"content":"legacy data","computer":"fixture","project":"","emotion":0,"importance":"important","created_at":stamp,"updated_at":stamp,"parent_id":""}),
        )?,
        "alice",
    )?;
    let store = LocalStore::open(path)?;
    assert!(store.put_inner(&row, true)?);
    let key = format!("v1_memory_receipt_{}", digest(id));
    store.meta_set(&key,&json!({"operation_id":id,"idempotency_key":null,"fingerprint":"a".repeat(64),"outcome":"committed","memory_id":id,"record_revision":null,"committed_at":stamp,"snapshot":row,"parent_id":""}).to_string())?;
    Ok(())
}
impl Fixture {
    fn new() -> Result<Self> {
        let isolate = crate::test_lock::Isolate::new()?;
        let root = isolate.path().canonicalize()?;
        #[cfg(windows)]
        let root = LocalSpaceNamespace::make_fixture_installation(&root)?;
        std::env::set_var("RSRS_DATA_DIR", &root);

        let (factor, urk, salt, wrapped, nonce) = auth::new_vault_v4()?;
        let bytes = serde_json::to_vec(
            &json!({"user":"alice","addr":ADDRESS,"vault_version":4,"kdf_salt":salt,"wrapped_urk":wrapped,"urk_nonce":nonce}),
        )?;
        fs::write(root.join("session.json"), &bytes)?;
        let session_sha256 = digest(bytes);
        let identity = HostAuthIdentity::Bound {
            account_id: digest("alice"),
            session_sha256: session_sha256.clone(),
        };
        let material = HostAuthSessionMaterial {
            session_sha256,
            factors: HostAuthVaultFactors::V4 {
                super_password: factor,
            },
        };
        let keys = SessionKeys::from_urk(urk)?;
        let lock = LibraryLock::try_acquire(&root)?;
        let library = RuntimeLibrary::legacy(&keys, "alice", &root);
        let mut aliases = BTreeMap::new();
        let mut active = String::new();
        seed(&root.join("rsrs.db"), &keys, "parent")?;
        for name in ["alpha", "beta"] {
            let (id, _) = library
                .create_device_space(&lock, "original".into(), || true, || true)?
                .into_legacy_alias();
            library
                .patch_device_space(
                    &lock,
                    &id,
                    DeviceSpacePatch {
                        name: Some(name.into()),
                        active: Some(name == "beta"),
                    },
                    || true,
                )?
                .context("missing fixture child")?;
            seed(
                &root
                    .join(".respire-local-spaces-v1")
                    .join(&id)
                    .join("onememory.db"),
                &keys,
                name,
            )?;
            active = id.clone();
            aliases.insert(id, name.to_owned());
        }
        Ok(Self {
            root,
            identity,
            material,
            aliases,
            active,
            uncaptured: BTreeMap::new(),
            _isolate: isolate,
        })
    }
    fn request(&self) -> PreviewMigration<'_> {
        PreviewMigration {
            installation: &self.root,
            profile: &self.root,
            identity: &self.identity,
            aliases: &self.aliases,
            selected: Some(&self.active),
            destination: Some(ADDRESS),
            epoch: None,
            backup_budget: u64::MAX,
            uncaptured: &self.uncaptured,
        }
    }
    fn stores(&self) -> Vec<PathBuf> {
        self.aliases
            .keys()
            .map(|id| {
                self.root
                    .join(".respire-local-spaces-v1")
                    .join(id)
                    .join("onememory.db")
            })
            .chain(std::iter::once(self.root.join("rsrs.db")))
            .collect()
    }
    fn interrupt(&self, lock: &LibraryLock, count: usize) -> Result<()> {
        let paths = self.stores();
        let result = lock.run_preview(&self.request(), Some(&self.material), &|| {
            if version(&paths[count - 1])? == 2 {
                anyhow::bail!("interrupted")
            }
            Ok(())
        });
        assert_eq!(result.unwrap_err().to_string(), "interrupted");
        assert!(lock.preview_migration_pending()?);
        assert!(!RuntimeLibrary::has_local_parent(&self.root)?);
        Ok(())
    }
}

#[test]
fn restart_after_each_commit_and_replay_preserves_receipts_and_delivery() -> Result<()> {
    for count in 1..=3 {
        let fx = Fixture::new()?;
        let paths = fx.stores();
        let before = paths.iter().map(|p| queue(p)).collect::<Result<Vec<_>>>()?;
        fx.interrupt(&LibraryLock::try_acquire(&fx.root)?, count)?;
        let lock = LibraryLock::try_acquire(&fx.root)?;
        let scope =
            lock.migrate_preview(&fx.request(), (count < 3).then_some(&fx.material), || false)?;
        assert!(!lock.preview_migration_pending()?);
        assert_eq!(scope, lock.migrate_preview(&fx.request(), None, || false)?);
        assert!(lock.rollback_preview_migration().is_err());
        auth::with_runtime_library(&fx.root, |owner, _, lib| -> Result<()> {
            assert_eq!(owner, "alice");
            assert_eq!(lib.active_device_space(&lock)?.as_ref(), Some(&fx.active));
            assert_eq!(
                lib.list_device_spaces(&lock)?
                    .into_iter()
                    .map(|s| s.into_legacy_alias())
                    .collect::<BTreeMap<_, _>>(),
                fx.aliases
            );
            Ok(())
        })?
        .context("missing local authority")??;
        for (i, path) in paths.iter().enumerate() {
            let (op, state) = queue(path)?;
            assert_eq!(op, before[i].0);
            assert_eq!(state, if i == 2 { "pending" } else { "device_pending" });
            let store = LocalStore::open_preview(path)?;
            let id = if i == 2 {
                "parent"
            } else {
                fx.aliases.values().nth(i).unwrap()
            };
            let receipt: Value = serde_json::from_str(
                &store
                    .meta_get(&format!("v1_memory_receipt_{}", digest(id)))?
                    .unwrap(),
            )?;
            assert_eq!(receipt["item"]["content"], "legacy data");
            assert!(receipt["snapshot"].is_object());
            assert_eq!(
                fs::read_dir(path.parent().unwrap())?
                    .filter_map(|entry| entry.ok())
                    .filter(|entry| entry.file_name().to_string_lossy().contains(".bak-pre-v2-"))
                    .count(),
                1
            );
        }
    }
    Ok(())
}

#[test]
fn cancel_after_child_commit_restores_verified_set() -> Result<()> {
    let fx = Fixture::new()?;
    let lock = LibraryLock::try_acquire(&fx.root)?;
    let paths = fx.stores();
    let before = paths.iter().map(|p| queue(p)).collect::<Result<Vec<_>>>()?;
    let err = lock
        .migrate_preview(&fx.request(), Some(&fx.material), || {
            version(&paths[0]).unwrap() == 2
        })
        .unwrap_err();
    assert!(err.is::<Cancelled>(), "{err:#}");
    assert!(!lock.preview_migration_pending()?);
    lock.rollback_preview_migration()?;
    for (i, path) in paths.iter().enumerate() {
        assert_eq!(version(path)?, 1);
        assert_eq!(queue(path)?, before[i]);
    }
    assert!(!RuntimeLibrary::has_local_parent(&fx.root)?);
    lock.migrate_preview(&fx.request(), Some(&fx.material), || false)?;
    Ok(())
}

#[test]
fn invalid_member_manifest_stops_before_any_conversion() -> Result<()> {
    let fx = Fixture::new()?;
    let lock = LibraryLock::try_acquire(&fx.root)?;
    let paths = fx.stores();
    let db = Connection::open(paths.last().unwrap())?;
    db.execute("INSERT INTO meta(key,value) VALUES(NULL,'preserve')", [])?;
    drop(db);
    let error = lock
        .migrate_preview(&fx.request(), Some(&fx.material), || false)
        .unwrap_err();
    assert_eq!(error.to_string(), "null migration identity");
    for path in paths {
        assert_eq!(
            version(&path)?,
            1,
            "{} converted before admission",
            path.display()
        );
    }
    assert!(!lock.preview_migration_pending()?);
    Ok(())
}

#[test]
fn hold_on_ambiguous_claim_or_changed_committed_rows() -> Result<()> {
    let fx = Fixture::new()?;
    let lock = LibraryLock::try_acquire(&fx.root)?;
    let mut request = fx.request();
    request.selected = None;
    assert!(lock
        .migrate_preview(&request, Some(&fx.material), || false)
        .is_err());
    request = fx.request();
    request.backup_budget = 1;
    assert!(lock
        .migrate_preview(&request, Some(&fx.material), || false)
        .is_err());
    assert!(!lock.preview_migration_pending()?);
    fx.interrupt(&lock, 2)?;
    let paths = fx.stores();
    let claim = paths[0].with_file_name("owner.receipt");
    let original = fs::read(&claim)?;
    fs::write(&claim, b"changed")?;
    assert!(lock
        .migrate_preview(&fx.request(), Some(&fx.material), || false)
        .is_err());
    assert!(lock.rollback_preview_migration().is_err());
    fs::write(claim, original)?;
    LocalStore::open_preview(&paths[0])?.meta_set("later-edit", "preserve")?;
    assert!(lock.rollback_preview_migration().is_err());
    assert!(lock
        .migrate_preview(&fx.request(), Some(&fx.material), || false)
        .is_err());
    assert!(lock.preview_migration_pending()?);
    assert_eq!(version(&paths[1])?, 2);
    assert_eq!(version(&paths[2])?, 1);
    Ok(())
}

#[test]
fn owner_dispatch_derives_selection_and_reopens_without_unlock() -> Result<()> {
    use respire_protocol::credentials::{RuntimeUnlock, CREDENTIAL_SCHEMA_V};
    let fx = Fixture::new()?;
    let lock = LibraryLock::try_acquire(&fx.root)?;
    assert!(lock.migrate_selected_preview(|| false).is_err());
    let HostAuthVaultFactors::V4 { super_password } = &fx.material.factors else {
        unreachable!()
    };
    auth::supply_runtime_session(RuntimeUnlock {
        schema_version: CREDENTIAL_SCHEMA_V,
        profile: fx.root.clone(),
        session_sha256: fx.material.session_sha256.clone(),
        instance_id: Uuid::new_v4().to_string(),
        generation: 1,
        super_password: Some(super_password.clone()),
        login_password: None,
        legacy_secret: None,
        provider_credentials: Vec::new(),
    })?;
    let inactive = fx.aliases.keys().find(|id| **id != fx.active).unwrap();
    let claim = fx
        .root
        .join(".respire-local-spaces-v1")
        .join(inactive)
        .join("owner.receipt");
    let original = fs::read(&claim)?;
    fs::write(&claim, b"invalid")?;
    assert!(lock.migrate_selected_preview(|| false).is_err());
    assert!(!lock.preview_migration_pending()?);
    fs::write(&claim, original)?;
    fx.interrupt(&lock, 1)?;
    assert!(auth::with_runtime_library(&fx.root, |_, _, _| ()).is_err());
    let scope = lock.migrate_selected_preview(|| false);
    auth::clear_runtime_session()?;
    let scope = scope?;
    assert_eq!(scope, lock.migrate_selected_preview(|| false)?);
    assert_eq!(scope, lock.migrate_selected_preview(|| false)?);
    assert_eq!(scope.owner, "alice");
    Ok(())
}

#[test]
fn publication_restart_or_rollback_at_each_receipt() -> Result<()> {
    for boundary in 0..=4 {
        let fx = Fixture::new()?;
        let lock = LibraryLock::try_acquire(&fx.root)?;
        let area = LocalSpaceNamespace::open(&fx.root)?;
        let index = std::cell::Cell::new(0);
        let result = lock.run_preview(&fx.request(), Some(&fx.material), &|| {
            if Journal::read(&area)?.is_some_and(|j| j.phase == Phase::Publishing) {
                if index.get() == boundary {
                    anyhow::bail!("publication interrupted")
                }
                index.set(index.get() + 1);
            }
            Ok(())
        });
        assert_eq!(result.unwrap_err().to_string(), "publication interrupted");
        assert!(lock.preview_migration_pending()?);
        assert_eq!(RuntimeLibrary::has_local_parent(&fx.root)?, boundary == 4);
        drop(lock);
        let lock = LibraryLock::try_acquire(&fx.root)?;
        if boundary == 3 {
            assert!(lock
                .migrate_selected_preview(|| true)
                .unwrap_err()
                .is::<Cancelled>());
            for path in fx.stores() {
                assert_eq!(version(&path)?, 1);
            }
        } else {
            let scope = lock.migrate_selected_preview(|| false)?;
            assert_eq!(scope, lock.migrate_selected_preview(|| false)?);
        }
        assert!(!lock.preview_migration_pending()?);
    }
    Ok(())
}

#[test]
fn offline_dispatch_requires_committed_keygen_receipt() -> Result<()> {
    use respire_protocol::credentials::{RuntimeUnlock, CREDENTIAL_SCHEMA_V};
    let isolate = crate::test_lock::Isolate::new()?;
    let _mock = crate::migration::memory_keyring_for_test();
    let root = isolate.path().canonicalize()?;
    #[cfg(windows)]
    let root = LocalSpaceNamespace::make_fixture_installation(&root)?;
    std::env::set_var("RSRS_DATA_DIR", &root);
    let (factor, _, kdf_salt, wrapped_urk, urk_nonce) = auth::new_vault_v4()?;
    let id = Uuid::new_v4().to_string();
    let material = respire_protocol::HostAuthKeygenMaterial {
        super_password: factor.clone(),
        kdf_salt,
        wrapped_urk,
        urk_nonce,
        keyring_account: format!("login-{id}"),
        keyring_backend: "native".into(), // Metadata only. The fixture installs an in-memory keyring.
    };
    let ownership = login_transaction::AuthOwnership::acquire(&root, &root)?;
    let receipt = login_transaction::control_keygen(
        &ownership,
        &HostAuthIdentity::Absent,
        &id,
        &id,
        false,
        false,
        Some(&material),
    )?;
    drop(ownership);
    let lock = LibraryLock::try_acquire(&root)?;
    drop(LocalStore::open(&root.join("rsrs.db"))?);
    let mut changed = fs::read(root.join("session.json"))?;
    changed.push(b' ');
    assert!(login_transaction::preview_identity(&root, &root, &changed).is_err());
    auth::supply_runtime_session(RuntimeUnlock {
        schema_version: CREDENTIAL_SCHEMA_V,
        profile: root.clone(),
        session_sha256: receipt.session_sha256.context("receipt")?,
        instance_id: Uuid::new_v4().to_string(),
        generation: 1,
        super_password: Some(factor),
        login_password: None,
        legacy_secret: None,
        provider_credentials: Vec::new(),
    })?;

    let result = lock.migrate_selected_preview(|| false);
    auth::clear_runtime_session()?;
    let scope = result?;
    assert_eq!(scope.owner, "local");
    assert_eq!(scope, lock.migrate_selected_preview(|| false)?);
    Ok(())
}
