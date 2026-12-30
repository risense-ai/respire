use super::{current_runtime_session, SessionKeys, RUNTIME_SESSION};
use crate::transport::local::{LocalRecord, LocalStore};
use anyhow::Result;

/// Only typed library operations can use the verified vault.
pub struct RuntimeLibrary<'a>(pub(super) &'a SessionKeys, &'a str, &'a std::path::Path);

#[path = "backup_vault.rs"]
mod backup_vault;

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
#[path = "device_spaces.rs"]
mod device_spaces;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub use device_spaces::{
    valid_device_space_name, DeviceSpaceAuthorityChanged, DeviceSpacePatch, DeviceSpaceRetirement,
    DeviceSpaceTarget,
};

pub fn with_runtime_library<T>(
    canonical_profile: &std::path::Path,
    action: impl FnOnce(&str, uuid::Uuid, RuntimeLibrary<'_>) -> T,
) -> Result<Option<T>> {
    let Some(session) = verified_session(canonical_profile)? else {
        return Ok(None);
    };
    let Some(owner) = session.owner.as_deref() else {
        return Ok(None);
    };
    Ok(Some(action(
        owner,
        session.authority_epoch,
        RuntimeLibrary(&session.keys, owner, &session.profile),
    )))
}

pub fn open_runtime_model_switch_row(
    canonical_profile: &std::path::Path,
    stored: &LocalRecord,
) -> Result<Option<crate::MemoryEntry>> {
    let Some(_) = verified_session(canonical_profile)? else {
        return Ok(None);
    };
    Ok(Some(stored.entry.clone()))
}

pub(super) fn verified_session(profile: &std::path::Path) -> Result<Option<super::RuntimeSession>> {
    let snapshot = RUNTIME_SESSION.lock()
        .map_err(|_| anyhow::anyhow!("runtime session lock poisoned"))?.clone();
    let Some(snapshot) = snapshot else { return Ok(None) };
    if !current_runtime_session(&snapshot, profile)? {
        return Ok(None);
    }
    let current = RUNTIME_SESSION.lock()
        .map_err(|_| anyhow::anyhow!("runtime session lock poisoned"))?;
    let live = current.as_ref().is_some_and(|session| {
        session.profile == snapshot.profile && session.authority_epoch == snapshot.authority_epoch
    });
    drop(current);
    Ok(live.then_some(snapshot))
}

/// Keeps the verified keys private while a switch runs between vault checks.
pub struct ModelSwitchVault(SessionKeys);

impl RuntimeLibrary<'_> {
    pub(crate) fn upgrade_local_library(profile: &std::path::Path, path: &std::path::Path,
        ownership: &crate::lock::LibraryLock) -> Result<Option<crate::transport::local::RestoreOutcome>> {
        anyhow::ensure!(ownership.protects(profile)? && path == crate::service::database_path(profile)?,
            "runtime conversion requires matching root library ownership");
        let session = verified_session(profile)?.ok_or_else(||
            anyhow::Error::new(super::SessionCredentialRequired(
                "legacy library awaits its original key for verified plaintext conversion")))?;
        LocalStore::upgrade_plaintext_library(path, &session.keys, || {
            anyhow::ensure!(ownership.protects(profile)?, "runtime library ownership changed");
            anyhow::ensure!(verified_session(profile)?.is_some_and(|live|
                live.authority_epoch == session.authority_epoch && live.session == session.session),
                "runtime library authority changed before conversion publication");
            Ok(())
        })
    }

    pub fn model_switch_vault(&self) -> ModelSwitchVault {
        ModelSwitchVault(self.0.clone())
    }
}

impl ModelSwitchVault {
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub fn with_device_space_read_only<T>(
        &self, account: &str, profile: &std::path::Path, installation: &std::path::Path, raw: &str,
        current: impl Fn() -> bool, run: impl FnOnce(&LocalStore) -> T,
    ) -> Result<Option<T>> {
        device_spaces::with_device_space_reader(&self.0, account, profile, installation, raw,
            current, run, true, false)
    }

    pub fn with_library<T>(&self, owner: &str, profile: &std::path::Path,
        run: impl FnOnce(RuntimeLibrary<'_>) -> T) -> T {
        run(RuntimeLibrary(&self.0, owner, profile))
    }

    pub fn from_session(keys: SessionKeys) -> Self {
        Self(keys)
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub fn with_device_space_store<T>(
        &self,
        target: &DeviceSpaceTarget,
        current: impl Fn() -> bool,
        run: impl FnOnce(&LocalStore) -> T,
    ) -> Result<Option<T>> {
        device_spaces::with_device_space_store_in(
            &self.0,
            &target.account,
            &target.profile,
            &target.installation,
            &target.raw,
            current,
            run,
            true,
        )
    }

}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{clear_runtime_session, new_vault_v4, supply_runtime_session, write_session_json};
    use respire_protocol::credentials::{RuntimeUnlock, CREDENTIAL_SCHEMA_V};
    use serde_json::json;
    use sha2::{Digest, Sha256};

    fn dependency_commit_fence(library: &RuntimeLibrary<'_>, owner: &str, profile: &std::path::Path) -> Result<()> {
        let path = profile.join("rsrs.db");
        let store = LocalStore::open_plaintext(&path)?;
        store.meta_set("memory_metadata_v1_enabled", "1")?;
        let mut entry: crate::MemoryEntry = serde_json::from_value(json!({
            "id":"00000000-0000-4000-8000-000000000001","kind":"Context","tags":[],
            "title":"Source fence","content":"Fixture","user":owner,"computer":"","project":"",
            "created_at":"2026-12-01T00:00:00Z","updated_at":"2026-12-01T00:00:00Z",
            "emotion":-1,"parent_id":"","memory_contract":1,"summary":"Source fence"
        }))?;
        let mut other = entry.clone();
        other.id = "00000000-0000-4000-8000-000000000002".into();
        library.create_memory(&store, &other)?;
        let reference = |id: &str| serde_json::from_value::<crate::memory::model::SourceRef>(
            json!({"id":id,"revision":format!("sha256:{}", "0".repeat(64)),"required":true}));
        entry.metadata.source_refs = vec![reference(&other.id)?];
        let back = reference(&entry.id)?;
        let writer = LocalStore::open_plaintext(&path)?;
        let (start, begin) = std::sync::mpsc::channel();
        let (done, finished) = std::sync::mpsc::channel();
        std::thread::scope(|scope| -> Result<()> {
            let other_id = other.id.clone();
            let writer = scope.spawn(move || -> Result<Option<crate::MemoryEntry>> {
                begin.recv_timeout(std::time::Duration::from_secs(5))?;
                let result = library.update_memory_exact(&writer, &other_id, |entry| entry.metadata.source_refs = vec![back]);
                done.send(())?;
                result
            });
            let mut blocked = false;
            library.create_memory_with_admission(&store, &entry, None, || {
                start.send(()).unwrap();
                blocked = matches!(finished.recv_timeout(std::time::Duration::from_millis(100)), Err(std::sync::mpsc::RecvTimeoutError::Timeout));
                true
            })?;
            let result = writer.join().unwrap();
            assert!(blocked, "source check must retain its writer through commit");
            assert!(result.unwrap_err().to_string().contains("required source cycle"));
            Ok(())
        })?;
        assert!(store.entry_record(&other.id)?.unwrap().entry.metadata.source_refs.is_empty());
        assert_eq!(store.entry_record(&entry.id)?.unwrap().entry.metadata.source_refs, entry.metadata.source_refs);
        Ok(())
    }

    #[test]
    fn runtime_callback_releases_session_lock_and_rejects_changed_session() -> Result<()> {
        let _isolate = crate::test_lock::Isolate::new()?;
        let (credential, _, salt, wrapped, nonce) = new_vault_v4()?;
        let path = write_session_json(&json!({
            "user": "callback-owner", "vault_version": 4, "kdf_salt": salt,
            "wrapped_urk": wrapped, "urk_nonce": nonce,
        }))?;
        let profile = crate::service::data_dir().canonicalize()?;
        let mut input = json!({
            "schema_version": CREDENTIAL_SCHEMA_V, "profile": profile,
            "session_sha256": format!("{:x}", Sha256::digest(std::fs::read(&path)?)),
            "instance_id": uuid::Uuid::new_v4().to_string(), "generation": 1,
        });
        input["super_password"] = json!(credential);
        supply_runtime_session(serde_json::from_value(input)?)?;
        let released = with_runtime_library(&profile, |owner, _, library| -> Result<bool> {
            assert_eq!(owner, "callback-owner");
            let released = RUNTIME_SESSION.try_lock().is_ok();
            dependency_commit_fence(&library, owner, &profile)?;
            Ok(released)
        })?.transpose()?;
        assert_eq!(released, Some(true));
        let mut changed = super::super::read_session_json()?;
        changed["user"] = json!("replacement-owner");
        write_session_json(&changed)?;
        assert!(with_runtime_library(&profile, |_, _, _| () )?.is_none());
        clear_runtime_session()?;
        Ok(())
    }

    #[test]
    fn first_read_only_device_recall_upgrades_with_original_authority() -> Result<()> {
        use crate::transport::MemoryTransport;
        use respire_spawn::owner_credential::LocalSpaceNamespace;
        let isolate = crate::test_lock::Isolate::new()?;
        #[cfg(windows)]
        let installation = LocalSpaceNamespace::make_fixture_installation(isolate.path())?;
        #[cfg(not(windows))]
        let installation = isolate.path().canonicalize()?;
        let installation = installation.canonicalize()?;
        std::env::set_var("RSRS_DATA_DIR", &installation);
        let profile = crate::service::data_dir().canonicalize()?;
        let ownership = crate::lock::LibraryLock::try_acquire(&profile)?;
        let keys = SessionKeys::from_urk([71; 32])?;
        let vault = ModelSwitchVault::from_session(keys.clone());
        let child = serde_json::to_value(vault.with_library("child-owner", &profile, |library|
            library.create_device_space(&ownership, "Legacy child".into(), || true, || true))?)?;
        let id = child["id"].as_str().ok_or_else(|| anyhow::anyhow!("device ID missing"))?;
        let area = LocalSpaceNamespace::open_existing(&installation)?
            .ok_or_else(|| anyhow::anyhow!("device namespace missing"))?;
        let candidate = uuid::Uuid::parse_str(id.strip_prefix("local-")
            .ok_or_else(|| anyhow::anyhow!("device ID prefix missing"))?)?.simple().to_string();
        let database = area.with_library_receipt(&candidate, |_| true,
            |path| path.join("onememory.db"))?
            .ok_or_else(|| anyhow::anyhow!("device library missing"))?;
        // Keep the production-created receipt, but supply an actual encrypted
        // library through the unchanged legacy writer, not a v2-shaped fixture.
        std::fs::remove_file(&database)?;
        let entry: crate::MemoryEntry = serde_json::from_value(json!({
            "id":"legacy-child-entry", "kind":"Context", "tags":["old,tag"],
            "title":"Legacy child", "content":"Original encrypted child body",
            "user":"payload-author", "computer":"fixture", "project":"",
            "created_at":"2026-10-27T09:00:00Z", "updated_at":"2026-10-27T09:00:00Z",
            "emotion":0, "parent_id":"", "importance":"trivial"
        }))?;
        let legacy = LocalStore::open(&database)?;
        let sealed = crate::MemoryEngine::seal_sync_snapshot(&keys, &entry, "child-owner")?;
        let payload: serde_json::Value = serde_json::from_str(
            &keys.decrypt_content(&sealed.ciphertext, &sealed.nonce)?)?;
        assert_eq!(entry.tags, ["old,tag"]);
        assert_eq!(payload["tags"], "old,tag");
        let expected = crate::MemoryEngine::open(&keys, &sealed)?;
        assert_eq!(expected.tags, ["old", "tag"], "the historical decoder splits CSV tags");
        legacy.put(&sealed)?;
        drop(legacy);
        let original = std::fs::read(&database)?;
        let recalls = std::cell::Cell::new(0);
        let rejected = vault.with_device_space_read_only("child-owner", &profile,
            &installation, id, || {
                recalls.set(recalls.get() + 1);
                recalls.get() < 3
            }, |store| store.entry_records(true)).and_then(Option::transpose);
        let error = rejected.err().ok_or_else(|| anyhow::anyhow!("withdrawn conversion admitted"))?;
        assert!(error.downcast_ref::<DeviceSpaceAuthorityChanged>().is_some(), "{error:#}");
        assert_eq!(recalls.get(), 3, "withdraw authority at final publication admission");
        assert_eq!(std::fs::read(&database)?, original);
        let source = vault.with_device_space_read_only("child-owner", &profile,
            &installation, id, || true, |store| -> Result<_> {
                assert!(store.meta_set("readonly_probe", "forbidden").is_err());
                crate::review::ReviewService::new(store, "child-owner")?.recall_source()
            })?.ok_or_else(|| anyhow::anyhow!("device recall missing"))??;
        let converted = rusqlite::Connection::open_with_flags(&database,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let tags: String = converted.query_row("SELECT tags FROM memories WHERE id=?1",
            [&entry.id], |row| row.get(0))?;
        assert_eq!(serde_json::from_str::<serde_json::Value>(&tags)?, json!(expected.tags));
        assert_eq!(serde_json::to_value(source.entries().collect::<Vec<_>>())?, json!([expected]));
        assert!(!LocalStore::plaintext_upgrade_required(&database)?);
        Ok(())
    }

    #[test]
    fn offline_session_can_open_model_switch_rows_until_cleared() -> Result<()> {
        for legacy in [false, true] {
            let _isolate = crate::test_lock::Isolate::new()?;
            clear_runtime_session()?;
            #[cfg(windows)]
            if legacy {
                let root = respire_spawn::owner_credential::LocalSpaceNamespace::make_fixture_installation(_isolate.path())?;
                std::env::set_var("RSRS_DATA_DIR", root);
            }
            let (super_password, urk, kdf_salt, wrapped_urk, urk_nonce) = new_vault_v4()?;
            let path = write_session_json(&json!({
                "vault_version": 4,
                "kdf_salt": kdf_salt,
                "wrapped_urk": wrapped_urk,
                "urk_nonce": urk_nonce,
            }))?;
            let profile = crate::service::data_dir().canonicalize()?;
            let entry: crate::MemoryEntry = serde_json::from_value(json!({
                "id": "offline-row", "kind": "Context", "tags": [], "title": "Offline title",
                "content": "Offline content", "user": "local", "computer": "fixture", "project": "",
                "created_at": "2026-10-27T09:00:00Z", "updated_at": "2026-10-27T09:00:00Z",
                "emotion": 0, "parent_id": "", "importance": "trivial",
            }))?;
            let database = profile.join("rsrs.db");
            let ownership = crate::lock::LibraryLock::try_acquire(&profile)?;
            if legacy {
                use crate::MemoryTransport;
                let store = LocalStore::open(&database)?;
                store.put(&crate::MemoryEngine::seal_sync_snapshot(&SessionKeys::from_urk(urk)?, &entry, "local")?)?;
                drop(store);
                let before = std::fs::read(&database)?;
                let error = RuntimeLibrary::upgrade_local_library(&profile, &database, &ownership)
                    .err().ok_or_else(|| anyhow::anyhow!("locked legacy library was converted"))?;
                assert!(error.downcast_ref::<super::super::SessionCredentialRequired>().is_some());
                assert_eq!(std::fs::read(&database)?, before);
            } else {
                LocalStore::open_plaintext(&database)?.put_entry(&entry, "local", &entry.updated_at, false, None, &[])?;
            }
            supply_runtime_session(RuntimeUnlock {
                schema_version: CREDENTIAL_SCHEMA_V,
                profile: profile.clone(),
                session_sha256: format!("{:x}", Sha256::digest(std::fs::read(path)?)),
                instance_id: uuid::Uuid::new_v4().to_string(),
                generation: 1,
                super_password: Some(super_password),
                login_password: None,
                legacy_secret: None,
                provider_credentials: Vec::new(),
            })?;

            if legacy {
                let other = tempfile::tempdir()?;
                let wrong = crate::lock::LibraryLock::try_acquire(other.path())?;
                let before = std::fs::read(&database)?;
                assert!(RuntimeLibrary::upgrade_local_library(&profile, &database, &wrong).is_err());
                assert_eq!(std::fs::read(&database)?, before);
                let outcome = RuntimeLibrary::upgrade_local_library(&profile, &database, &ownership)?
                    .ok_or_else(|| anyhow::anyhow!("ownerless library was not upgraded"))?;
                assert!(outcome.post_commit_warning.is_none());
                assert!(RuntimeLibrary::upgrade_local_library(&profile, &database, &ownership)?.is_none());
            }
            let store = LocalStore::open_plaintext(&database)?;
            let stored = store.entry_record(&entry.id)?.ok_or_else(|| anyhow::anyhow!("offline row missing"))?;
            let owner_library = with_runtime_library(&profile, |_, _, _| ());
            let opened = open_runtime_model_switch_row(&profile, &stored);
            clear_runtime_session()?;

            assert!(owner_library?.is_none());
            let opened = opened?.ok_or_else(|| anyhow::anyhow!("offline model switch row unavailable"))?;
            assert_eq!(opened.title, entry.title);
            assert_eq!(opened.content, entry.content);
            assert!(open_runtime_model_switch_row(&profile, &stored)?.is_none());
        }
        Ok(())
    }
}
