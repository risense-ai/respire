use super::{current_runtime_session, SessionKeys, RUNTIME_SESSION};
use crate::{
    core_sdk::profiles::Selection, memory::search::Embedder, transport::local::LocalStore,
};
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
    stored: &crate::StoredMemory,
) -> Result<Option<crate::MemoryEntry>> {
    let Some(session) = verified_session(canonical_profile)? else {
        return Ok(None);
    };
    Ok(Some(crate::MemoryEngine::open(&session.keys, stored)?))
}

pub(super) fn profile_allows_keyless_local(profile: &std::path::Path) -> Result<bool> {
    if profile.join("session.json").exists()
        || profile.canonicalize()? != crate::service::main_data_dir().canonicalize()? {
        return Ok(false);
    }
    let path = crate::service::database_path(profile)?;
    if !path.exists() { return Ok(true); }
    let db = rusqlite::Connection::open_with_flags(path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
    for (table, query) in [
        ("memories", "SELECT NOT EXISTS(SELECT 1 FROM memories WHERE ciphertext <> '' AND COALESCE(purged,0)=0)"),
        ("meta", "SELECT NOT EXISTS(SELECT 1 FROM meta WHERE key IN ('sync_binding_v1', 'sync_v2_epoch', 'sync_cursor'))"),
    ] {
        let present: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
            [table], |row| row.get(0))?;
        if present && !db.query_row(query, [], |row| row.get::<_, bool>(0))? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Return only verified vault material for opportunistic legacy upgrades.
pub fn verified_vault_keys(profile: &std::path::Path) -> Result<Option<SessionKeys>> {
    Ok(verified_session(&profile.canonicalize()?)?
        .filter(|session| session.keys.has_vault()).map(|session| session.keys))
}

pub(super) fn verified_session(profile: &std::path::Path) -> Result<Option<super::RuntimeSession>> {
    let snapshot = RUNTIME_SESSION.lock()
        .map_err(|_| anyhow::anyhow!("runtime session lock poisoned"))?.clone();
    if let Some(snapshot) = snapshot {
        let valid = if snapshot.session == "keyless-local-v2" {
            snapshot.profile == profile && !profile.join("session.json").exists()
                && crate::service::data_dir().canonicalize()? == profile
        } else { current_runtime_session(&snapshot, profile)? };
        let mut current = RUNTIME_SESSION.lock()
            .map_err(|_| anyhow::anyhow!("runtime session lock poisoned"))?;
        let live = current.as_ref().is_some_and(|session| {
            session.profile == snapshot.profile && session.authority_epoch == snapshot.authority_epoch
        });
        if live && !valid && snapshot.session == "keyless-local-v2" { *current = None; }
        return Ok((live && valid).then_some(snapshot));
    }
    if crate::service::data_dir().canonicalize()? != profile || !profile_allows_keyless_local(profile)? {
        return Ok(None);
    }
    let session = super::RuntimeSession {
        profile: profile.to_path_buf(), session: "keyless-local-v2".into(),
        keys: SessionKeys::local_only(), owner: Some("local".into()),
        authority_epoch: uuid::Uuid::new_v4(),
    };
    let mut current = RUNTIME_SESSION.lock()
        .map_err(|_| anyhow::anyhow!("runtime session lock poisoned"))?;
    if current.is_some() || profile.join("session.json").exists() { return Ok(None); }
    *current = Some(session.clone());
    Ok(Some(session))
}

/// Keeps the verified keys private while a switch runs between vault checks.
pub struct ModelSwitchVault(SessionKeys);

impl RuntimeLibrary<'_> {
    /// Decrypt one prepared candidate input under the live Runtime vault.
    /// This returns no key or session context to the isolate.
    pub fn open_model_switch_row(&self, stored: &crate::StoredMemory) -> Result<crate::MemoryEntry> {
        crate::MemoryEngine::open(self.0, stored)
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
            current, run, LocalStore::open_read_only, false)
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

    /// Repair missing or outdated memory embeddings in `store` for `model` without activating yet.
    pub fn rebuild_index_with_progress(
        &self,
        store: &LocalStore,
        embedder: &impl Embedder,
        model: &str,
        progress: impl FnMut(usize, usize) -> Result<()>,
    ) -> Result<usize> {
        store.build_index_with_progress(&self.0, embedder, model, false, progress)
    }

    pub fn build_main(
        &self,
        store: &LocalStore,
        embedder: &impl Embedder,
        target: &Selection,
        progress: impl FnMut(usize, usize) -> Result<()>,
    ) -> Result<usize> {
        store.build_candidate_index_with_progress(&self.0, embedder, target, progress)
    }

    pub fn build_diary(
        &self,
        store: &LocalStore,
        embedder: &impl Embedder,
        check: impl FnMut() -> Result<()>,
        commit: impl FnMut(&mut dyn FnMut() -> Result<()>) -> Result<()>,
        progress: impl FnMut(usize, Option<usize>) -> Result<()>,
    ) -> Result<()> {
        crate::diary::rebuild_with_progress(store, &self.0, embedder, check, commit, progress)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{clear_runtime_session, new_vault_v4, supply_runtime_session, write_session_json};
    use respire_protocol::credentials::{RuntimeUnlock, CREDENTIAL_SCHEMA_V};
    use serde_json::json;
    use sha2::{Digest, Sha256};
    use crate::transport::MemoryTransport;

    fn fresh_profile(isolate: &crate::test_lock::Isolate) -> Result<std::path::PathBuf> {
        clear_runtime_session()?;
        #[cfg(windows)]
        let root = respire_spawn::owner_credential::LocalSpaceNamespace::make_fixture_installation(
            &isolate.path().canonicalize()?)?;
        #[cfg(not(windows))]
        let root = isolate.path().canonicalize()?;
        std::env::set_var("RSRS_DATA_DIR", &root);
        Ok(root)
    }

    fn unlock_fixture(profile: &std::path::Path, credential: String) -> Result<()> {
        supply_runtime_session(serde_json::from_value(json!({
            "schema_version": CREDENTIAL_SCHEMA_V, "profile": profile,
            "session_sha256": format!("{:x}", Sha256::digest(std::fs::read(profile.join("session.json"))?)),
            "instance_id": uuid::Uuid::new_v4().to_string(), "generation": 1,
            "super_password": credential,
        }))?)
    }

    #[test]
    fn fresh_main_profile_starts_keyless() -> Result<()> {
        let isolate = crate::test_lock::Isolate::new()?;
        let profile = fresh_profile(&isolate)?;
        assert!(profile_allows_keyless_local(&profile)?);
        let (keys, owner) = crate::auth::load_local_session_with_owner()?;
        assert!(!keys.has_vault());
        assert_eq!(owner.as_deref(), Some("local"));
        let session = verified_session(&profile)?.ok_or_else(|| anyhow::anyhow!("missing local session"))?;
        assert_eq!(session.session, "keyless-local-v2");
        assert!(!current_runtime_session(&session, &profile)?);
        assert!(verified_vault_keys(&profile)?.is_none());
        assert!(!profile.join("session.json").exists());
        let ownership = crate::lock::LibraryLock::try_acquire(&profile)?;
        let (store, _) = crate::service::open_runtime_store(&ownership)?;
        assert!(!store.has_unmigrated_ciphertext()?);
        assert_eq!(with_runtime_library(&profile, |owner, _, _| owner.to_owned())?, Some("local".into()));
        clear_runtime_session()?;
        Ok(())
    }

    #[test]
    fn account_and_synced_profiles_without_session_stay_locked() -> Result<()> {
        let isolate = crate::test_lock::Isolate::new()?;
        let profile = fresh_profile(&isolate)?;
        let account = profile.join("accounts").join("fixture");
        std::fs::create_dir_all(&account)?;
        assert!(!profile_allows_keyless_local(&account)?);
        assert!(verified_session(&account)?.is_none());
        crate::service::set_data_dir(account.to_str().ok_or_else(|| anyhow::anyhow!("profile encoding"))?)?;
        let error = crate::auth::load_local_session().err().ok_or_else(|| anyhow::anyhow!("account profile unlocked"))?;
        assert!(error.is::<crate::auth::SessionCredentialRequired>());
        crate::service::set_data_dir(profile.to_str().ok_or_else(|| anyhow::anyhow!("profile encoding"))?)?;
        let db = rusqlite::Connection::open(crate::service::database_path(&profile)?)?;
        db.execute_batch("CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT);")?;
        for marker in ["sync_binding_v1", "sync_v2_epoch", "sync_cursor"] {
            db.execute("INSERT INTO meta VALUES(?1, '')", [marker])?;
            assert!(!profile_allows_keyless_local(&profile)?);
            assert!(verified_session(&profile)?.is_none());
            assert!(crate::auth::load_local_session().is_err());
            db.execute("DELETE FROM meta", [])?;
        }
        assert!(profile_allows_keyless_local(&profile)?);
        clear_runtime_session()?;
        Ok(())
    }

    #[test]
    fn keyless_probe_ignores_purged_ciphertext_and_rejects_unknown_schema() -> Result<()> {
        let isolate = crate::test_lock::Isolate::new()?;
        let profile = fresh_profile(&isolate)?;
        let db = rusqlite::Connection::open(crate::service::database_path(&profile)?)?;
        db.execute_batch("CREATE TABLE memories(ciphertext TEXT, purged INTEGER);
            INSERT INTO memories VALUES('legacy', 1), ('', 0);")?;
        assert!(profile_allows_keyless_local(&profile)?);
        db.execute("INSERT INTO memories VALUES('legacy', NULL)", [])?;
        assert!(!profile_allows_keyless_local(&profile)?);
        db.execute_batch("DROP TABLE memories; CREATE TABLE memories(id TEXT);")?;
        assert!(profile_allows_keyless_local(&profile).is_err());
        Ok(())
    }

    #[test]
    fn session_file_appearing_invalidates_cached_keyless_authority() -> Result<()> {
        let isolate = crate::test_lock::Isolate::new()?;
        let profile = fresh_profile(&isolate)?;
        assert!(verified_session(&profile)?.is_some());
        write_session_json(&json!({"user": "registered"}))?;
        assert!(verified_session(&profile)?.is_none());
        assert!(RUNTIME_SESSION.lock().map_err(|_| anyhow::anyhow!("session lock poisoned"))?.is_none());
        assert!(verified_session(&profile)?.is_none());
        assert!(verified_vault_keys(&profile)?.is_none());
        clear_runtime_session()?;
        Ok(())
    }

    #[test]
    fn legacy_ciphertext_requires_unlock_then_runtime_open_migrates_it() -> Result<()> {
        let isolate = crate::test_lock::Isolate::new()?;
        let profile = fresh_profile(&isolate)?;
        let path = crate::service::database_path(&profile)?;
        drop(LocalStore::open(&path)?);
        let (credential, urk, salt, wrapped, nonce) = new_vault_v4()?;
        let keys = SessionKeys::from_urk(urk)?;
        let payload = json!({
            "kind": "context", "tags": "", "title": "Legacy title", "content": "Legacy body",
            "user": "local", "computer": "fixture", "project": "",
            "created_at": "2026-01-01T00:00:00.000Z", "updated_at": "2026-01-01T00:00:00.000Z",
            "parent_id": "", "importance": "trivial", "emotion": 0.0,
        });
        let (nonce_enc, ciphertext) = keys.encrypt_content(&serde_json::to_string(&payload)?)?;
        let db = rusqlite::Connection::open(&path)?;
        crate::transport::local::register_witness_functions(&db)?;
        db.execute("INSERT INTO memories(id,user,ciphertext,nonce,updated_at) VALUES('legacy','local',?1,?2,'2026-01-01T00:00:00.000Z')",
            rusqlite::params![ciphertext, nonce_enc])?;
        drop(db);
        assert!(!profile_allows_keyless_local(&profile)?);
        assert!(verified_session(&profile)?.is_none());
        let error = crate::auth::load_local_session().err().ok_or_else(|| anyhow::anyhow!("legacy profile unlocked"))?;
        assert!(error.is::<crate::auth::SessionCredentialRequired>());
        let ownership = crate::lock::LibraryLock::try_acquire(&profile)?;
        let error = crate::service::open_runtime_store(&ownership).err()
            .ok_or_else(|| anyhow::anyhow!("legacy store opened without credentials"))?;
        assert!(error.is::<crate::auth::SessionCredentialRequired>());
        write_session_json(&json!({
            "user": "local", "vault_version": 4, "kdf_salt": salt,
            "wrapped_urk": wrapped, "urk_nonce": nonce,
        }))?;
        unlock_fixture(&profile, credential)?;
        assert!(verified_vault_keys(&profile)?.is_some());
        let (store, _) = crate::service::open_runtime_store(&ownership)?;
        assert!(!store.has_unmigrated_ciphertext()?);
        let rows = store.all(true)?;
        assert_eq!(rows.len(), 1);
        let entry = crate::MemoryEngine::open(&SessionKeys::local_only(), &rows[0])?;
        assert_eq!(entry.title, "Legacy title");
        assert_eq!(entry.content, "Legacy body");
        drop(store);
        assert!(!crate::service::open_runtime_store(&ownership)?.0.has_unmigrated_ciphertext()?);
        clear_runtime_session()?;
        Ok(())
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    #[test]
    fn keyless_device_spaces_survive_vault_registration() -> Result<()> {
        let isolate = crate::test_lock::Isolate::new()?;
        let profile = fresh_profile(&isolate)?;
        let ownership = crate::lock::LibraryLock::try_acquire(&profile)?;
        let raw = with_runtime_library(&profile, |_, _, library| -> Result<String> {
            let created = serde_json::to_value(library.create_device_space(
                &ownership, "Before registration".into(), || true, || true)?)?;
            let raw = created["id"].as_str().ok_or_else(|| anyhow::anyhow!("space ID missing"))?.to_owned();
            assert_eq!(library.list_device_spaces(&ownership)?.len(), 1);
            let updated = library.patch_device_space(&ownership, &raw, DeviceSpacePatch {
                name: Some("Renamed locally".into()), active: Some(true),
            }, || true)?.ok_or_else(|| anyhow::anyhow!("space missing"))?;
            assert_eq!(serde_json::to_value(updated)?["name"], "Renamed locally");
            assert_eq!(library.active_device_space(&ownership)?, Some(raw.clone()));
            assert!(matches!(library.delete_device_space(&ownership, &raw, || true)?, DeviceSpaceRetirement::Active));
            assert!(library.with_device_space_store(&ownership, &raw, || true, |store| store.all(true))?.is_some());
            library.restore_original_space(&ownership, || true)?;
            let spare = serde_json::to_value(library.create_device_space(
                &ownership, "Disposable".into(), || true, || true)?)?;
            let spare = spare["id"].as_str().ok_or_else(|| anyhow::anyhow!("space ID missing"))?;
            assert!(matches!(library.delete_device_space(&ownership, spare, || true)?, DeviceSpaceRetirement::Retired));
            assert!(library.get_device_space(&ownership, spare)?.is_none());
            library.patch_device_space(&ownership, &raw, DeviceSpacePatch {
                name: None, active: Some(true),
            }, || true)?;
            Ok(raw)
        })?.ok_or_else(|| anyhow::anyhow!("keyless library missing"))??;
        let (credential, _, salt, wrapped, nonce) = new_vault_v4()?;
        write_session_json(&json!({
            "user": "local", "vault_version": 4, "kdf_salt": salt,
            "wrapped_urk": wrapped, "urk_nonce": nonce,
        }))?;
        unlock_fixture(&profile, credential)?;
        with_runtime_library(&profile, |_, _, library| -> Result<()> {
            let listed = serde_json::to_value(library.list_device_spaces(&ownership)?)?;
            assert_eq!(listed[0]["name"], "Renamed locally");
            assert_eq!(listed[0]["active"], true);
            assert!(library.get_device_space(&ownership, &raw)?.is_some());
            library.restore_original_space(&ownership, || true)?;
            assert!(library.active_device_space(&ownership)?.is_none());
            assert!(matches!(library.delete_device_space(&ownership, &raw, || true)?, DeviceSpaceRetirement::Retired));
            assert!(library.list_device_spaces(&ownership)?.is_empty());
            let encrypted = serde_json::to_value(library.create_device_space(
                &ownership, "Vault space".into(), || true, || true)?)?;
            let encrypted = encrypted["id"].as_str().ok_or_else(|| anyhow::anyhow!("space ID missing"))?;
            library.patch_device_space(&ownership, encrypted, DeviceSpacePatch {
                name: Some("Vault rename".into()), active: Some(true),
            }, || true)?;
            assert_eq!(library.active_device_space(&ownership)?.as_deref(), Some(encrypted));
            let listed = serde_json::to_value(library.list_device_spaces(&ownership)?)?;
            assert_eq!(listed[0]["name"], "Vault rename");
            library.restore_original_space(&ownership, || true)?;
            assert!(matches!(library.delete_device_space(&ownership, encrypted, || true)?, DeviceSpaceRetirement::Retired));
            Ok(())
        })?.ok_or_else(|| anyhow::anyhow!("vault library missing"))??;
        clear_runtime_session()?;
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
        let released = with_runtime_library(&profile, |owner, _, _| {
            assert_eq!(owner, "callback-owner");
            RUNTIME_SESSION.try_lock().is_ok()
        })?;
        assert_eq!(released, Some(true));
        let mut changed = super::super::read_session_json()?;
        changed["user"] = json!("replacement-owner");
        write_session_json(&changed)?;
        assert!(with_runtime_library(&profile, |_, _, _| () )?.is_none());
        clear_runtime_session()?;
        Ok(())
    }

    #[test]
    fn offline_session_can_open_model_switch_rows_until_cleared() -> Result<()> {
        let _isolate = crate::test_lock::Isolate::new()?;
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
        let keys = SessionKeys::from_urk(urk)?;
        let stored = crate::MemoryEngine::seal_for_indexing(&keys, &entry, "local")?;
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

        let owner_library = with_runtime_library(&profile, |_, _, _| ());
        let opened = open_runtime_model_switch_row(&profile, &stored);
        clear_runtime_session()?;

        assert!(owner_library?.is_none());
        let opened = opened?.ok_or_else(|| anyhow::anyhow!("offline model switch row unavailable"))?;
        assert_eq!(opened.title, entry.title);
        assert_eq!(opened.content, entry.content);
        assert!(open_runtime_model_switch_row(&profile, &stored)?.is_none());
        Ok(())
    }
}
