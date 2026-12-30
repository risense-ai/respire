use super::{current_runtime_session, SessionKeys, RUNTIME_SESSION};
use crate::{
    core_sdk::profiles::Selection, memory::search::Embedder, transport::local::LocalStore,
};
use anyhow::Result;

/// Only typed library operations can use the verified vault.
pub struct RuntimeLibrary<'a>(pub(super) Result<(&'a SessionKeys, &'a str)>, &'a str, &'a std::path::Path);

impl RuntimeLibrary<'_> {
    pub(super) fn vault(&self) -> Result<(&SessionKeys, &str)> {
        self.0.as_ref().copied().map_err(|error| anyhow::anyhow!("{error:#}"))
    }

    pub fn cloud_account(&self) -> Result<&str> {
        self.vault().map(|(_, owner)| owner)
    }
}

/// Persist the library's local identity under its existing Runtime ownership.
pub fn initialize_local_identity(store: &LocalStore, ownership: &crate::lock::LibraryLock) -> Result<uuid::Uuid> {
    let profile = std::path::Path::new(store.library_identity()?).parent()
        .ok_or_else(|| anyhow::anyhow!("local library has no profile"))?.canonicalize()?;
    anyhow::ensure!(ownership.protects(&profile)?, "local library ownership changed");
    store.require_plaintext()?;
    store.write_transaction(|| {
        const KEY: &str = "local_identity_v1";
        if let Some(value) = store.meta_get(KEY)? {
            let identity = uuid::Uuid::parse_str(&value)?;
            anyhow::ensure!(identity.get_version_num() == 4 && identity.to_string() == value,
                "invalid local library identity");
            return Ok(identity);
        }
        let identity = uuid::Uuid::new_v4();
        store.meta_set(KEY, &identity.to_string())?;
        Ok(identity)
    })
}

/// Install the owned local library in the existing Runtime authority slot.
pub fn activate_runtime_library(store: &LocalStore, ownership: &crate::lock::LibraryLock) -> Result<uuid::Uuid> {
    let identity = initialize_local_identity(store, ownership)?;
    let profile = std::path::Path::new(store.library_identity()?).parent()
        .ok_or_else(|| anyhow::anyhow!("local library has no profile"))?.canonicalize()?;
    let mut current = RUNTIME_SESSION.lock().map_err(|_| anyhow::anyhow!("runtime session lock poisoned"))?;
    if !current.as_ref().is_some_and(|live| live.profile == profile && live.local_identity.as_deref() == Some(identity.to_string().as_str())) {
        let vault = current.as_ref().filter(|live| live.profile == profile).and_then(|live| live.vault.clone());
        *current = Some(super::RuntimeSession {
            profile: profile.to_owned(), local_identity: Some(identity.to_string()),
            authority_epoch: uuid::Uuid::new_v4(), vault,
        });
    }
    Ok(identity)
}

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
    let Some(owner) = session.local_identity.as_deref() else {
        return Ok(None);
    };
    // A Vault failure belongs to Vault operations; it must not deny local access.
    let vault = (|| {
        let vault = session.vault.as_ref().ok_or_else(|| anyhow::anyhow!("cloud credentials required for this operation"))?;
        anyhow::ensure!(super::current_runtime_vault(vault)?, "runtime vault session changed");
        Ok((&vault.keys, vault.owner.as_deref().ok_or_else(|| anyhow::anyhow!("cloud account binding required"))?))
    })();
    Ok(Some(action(
        owner,
        session.authority_epoch,
        RuntimeLibrary(vault, owner, &session.profile),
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

pub(super) fn verified_vault(profile: &std::path::Path) -> Result<Option<super::RuntimeVault>> {
    let Some(session) = verified_session(profile)? else { return Ok(None) };
    match session.vault {
        Some(vault) if super::current_runtime_vault(&vault)? => Ok(Some(vault)),
        _ => Ok(None),
    }
}

/// Keeps the verified keys private while a switch runs between vault checks.
pub struct ModelSwitchVault(std::result::Result<(SessionKeys, String), String>);

impl RuntimeLibrary<'_> {
    /// Decrypt one prepared candidate input under the live Runtime vault.
    /// This returns no key or session context to the isolate.
    pub fn open_model_switch_row(&self, stored: &crate::StoredMemory) -> Result<crate::MemoryEntry> {
        crate::MemoryEngine::open(self.0, stored)
    }

    pub fn model_switch_vault(&self) -> ModelSwitchVault {
        ModelSwitchVault(self.0.as_ref().map(|(keys, owner)| ((*keys).clone(), (*owner).to_owned()))
            .map_err(|error| format!("{error:#}")))
    }
}

impl ModelSwitchVault {
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub fn with_device_space_read_only<T>(
        &self, account: &str, profile: &std::path::Path, installation: &std::path::Path, raw: &str,
        current: impl Fn() -> bool, run: impl FnOnce(&LocalStore) -> T,
    ) -> Result<Option<T>> {
        device_spaces::with_device_space_reader(account, profile, installation, raw,
            current, run, LocalStore::open_read_only, false)
    }

    pub fn with_library<T>(&self, owner: &str, profile: &std::path::Path,
        run: impl FnOnce(RuntimeLibrary<'_>) -> T) -> T {
        run(RuntimeLibrary(self.0.as_ref().map(|(keys, cloud_owner)| (keys, cloud_owner.as_str()))
            .map_err(|error| anyhow::anyhow!("{error}")), owner, profile))
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub fn with_device_space_store<T>(
        &self,
        target: &DeviceSpaceTarget,
        current: impl Fn() -> bool,
        run: impl FnOnce(&LocalStore) -> T,
    ) -> Result<Option<T>> {
        device_spaces::with_device_space_store_in(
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

    #[test]
    fn local_identity_reopens_without_a_session_and_rejects_changed_ownership() -> Result<()> {
        let _isolate = crate::test_lock::Isolate::new()?;
        let profile = crate::service::data_dir().canonicalize()?;
        let ownership = crate::lock::LibraryLock::acquire(&profile, std::time::Duration::from_secs(1))?;
        let path = profile.join("rsrs.db");
        let store = LocalStore::open_plaintext(&path)?;
        let identity = activate_runtime_library(&store, &ownership)?;
        assert!(!profile.join("session.json").exists());
        assert_eq!(with_runtime_library(&profile, |owner, _, library| {
            assert!(library.sync_access(&store).is_err());
            owner.to_owned()
        })?, Some(identity.to_string()));
        assert!(super::super::load_local_session().is_err());
        drop(store);
        let store = LocalStore::open_plaintext(&path)?;
        assert_eq!(initialize_local_identity(&store, &ownership)?, identity);
        let other = tempfile::tempdir()?;
        let foreign = LocalStore::open_plaintext(&other.path().join("rsrs.db"))?;
        assert!(initialize_local_identity(&foreign, &ownership).is_err());
        assert!(foreign.meta_get("local_identity_v1")?.is_none());
        store.meta_set("local_identity_v1", "invalid")?;
        assert!(initialize_local_identity(&store, &ownership).is_err());
        assert_eq!(store.meta_get("local_identity_v1")?.as_deref(), Some("invalid"));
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
        let ownership = crate::lock::LibraryLock::acquire(&profile, std::time::Duration::from_secs(1))?;
        let identity = activate_runtime_library(&LocalStore::open_plaintext(&profile.join("rsrs.db"))?, &ownership)?;
        let mut input = json!({
            "schema_version": CREDENTIAL_SCHEMA_V, "profile": profile,
            "session_sha256": format!("{:x}", Sha256::digest(std::fs::read(&path)?)),
            "instance_id": uuid::Uuid::new_v4().to_string(), "generation": 1,
        });
        input["super_password"] = json!(credential);
        supply_runtime_session(serde_json::from_value(input)?)?;
        let released = with_runtime_library(&profile, |owner, _, _| {
            assert_eq!(owner, identity.to_string());
            RUNTIME_SESSION.try_lock().is_ok()
        })?;
        assert_eq!(released, Some(true));
        let mut changed = super::super::read_session_json()?;
        changed["user"] = json!("replacement-owner");
        write_session_json(&changed)?;
        assert!(super::super::with_runtime_session_owner(&profile, |_, _| ())?.is_none());
        assert_eq!(with_runtime_library(&profile, |owner, _, library| {
            assert!(library.vault().is_err());
            owner.to_owned()
        })?, Some(identity.to_string()));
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
