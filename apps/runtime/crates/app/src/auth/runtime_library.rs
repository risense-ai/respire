use super::{read_session_json, session_digest, SessionKeys, RUNTIME_SESSION};
use crate::{
    core_sdk::profiles::Selection, memory::search::Embedder, transport::local::LocalStore,
};
use anyhow::{Context, Result};

#[path = "local_scope.rs"]
mod local_scope;
use local_scope::LocalParent;

#[path = "profile_identity.rs"]
mod profile_identity;
pub use profile_identity::profile_identity;

#[cfg(test)]
#[path = "local_readiness.rs"]
mod local_readiness;

/// The dispatcher holds the ready connection for the lifetime of its library lock.
pub enum RuntimeStartup {
    Uninitialized,
    LockedLegacy,
    Ready {
        store: LocalStore,
        snapshot: Option<String>,
    },
}

/// Check only host-supplied material, including offline vaults without a cloud owner.
pub fn runtime_vault_available() -> Result<bool> {
    Ok(verified_snapshot(None, |_, _| ())?.is_some())
}

pub fn open_runtime_library(ownership: &crate::lock::LibraryLock) -> Result<RuntimeStartup> {
    use crate::service;
    service::validate_client_config()?;
    service::ensure_runtime_profile()?;
    let root = service::data_dir();
    anyhow::ensure!(ownership.protects(&root)?, "runtime library ownership mismatch");
    let path = service::database_path(&root)?;
    if ownership.preview_migration_pending()? {
        return Ok(RuntimeStartup::LockedLegacy);
    }
    if !path.try_exists()? {
        service::require_unused_profile(&root.canonicalize()?)?;
        return Ok(RuntimeStartup::Uninitialized);
    }
    if !LocalStore::preview_ready(&path)? {
        return Ok(RuntimeStartup::LockedLegacy);
    }
    let (store, snapshot) = service::open_runtime_store(ownership)?;
    Ok(RuntimeStartup::Ready { store, snapshot })
}

/// Local identity is independent of legacy credential availability.
pub struct RuntimeLibrary<'a>(Option<&'a SessionKeys>, &'a str, &'a std::path::Path, Option<&'a LocalParent>);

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
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    anyhow::ensure!(
        crate::migration::preview::pending_at(&crate::service::main_data_dir().canonicalize()?)?.is_none(),
        "Preview migration is pending"
    );
    if let Some(parent) = LocalParent::selected(canonical_profile)? {
        return Ok(Some(action(&parent.scope.owner, parent.epoch()?, parent.library())));
    }
    let Some(session) = verified_session(canonical_profile)? else {
        return Ok(None);
    };
    let Some(owner) = session.owner.as_deref() else {
        return Ok(None);
    };
    // A missing handoff must never downgrade a structured library to legacy access.
    let path = crate::service::database_path(canonical_profile)?;
    if path.try_exists()? {
        respire_core_sdk::with_index_root(Some(canonical_profile), || {
            anyhow::ensure!(!LocalStore::open_read_only(&path)?.has_structured_records()?,
                "missing local parent receipt");
            Ok(())
        })?;
    }
    Ok(Some(action(
        owner,
        session.authority_epoch,
        RuntimeLibrary::legacy(&session.keys, owner, &session.profile),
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
    verified_snapshot(Some(profile), |session, _| session.clone())
}

// Health and startup only need presence. Copy identity for the disk check and
// clone secret material only for callers that actually consume the vault.
fn verified_snapshot<T>(
    expected: Option<&std::path::Path>,
    copy: impl FnOnce(&super::RuntimeSession, serde_json::Value) -> T,
) -> Result<Option<T>> {
    let (profile, digest, epoch) = {
        let current = RUNTIME_SESSION.lock()
            .map_err(|_| anyhow::anyhow!("runtime session lock poisoned"))?;
        let Some(session) = current.as_ref() else { return Ok(None) };
        (session.profile.clone(), session.session.clone(), session.authority_epoch)
    };
    if expected.is_some_and(|path| path != profile)
        || crate::service::data_dir().canonicalize()? != profile
    {
        return Ok(None);
    }
    let data = read_session_json()?;
    if session_digest(&data)? != digest {
        return Ok(None);
    }
    let current = RUNTIME_SESSION.lock()
        .map_err(|_| anyhow::anyhow!("runtime session lock poisoned"))?;
    Ok(current.as_ref()
        .filter(|session| session.profile == profile && session.authority_epoch == epoch)
        .map(|session| copy(session, data)))
}

pub(crate) fn sync_keys(profile: &std::path::Path, epoch: uuid::Uuid) -> Result<SessionKeys> {
    let current = RUNTIME_SESSION.lock().map_err(|_| anyhow::anyhow!("runtime session lock poisoned"))?;
    let session = current.as_ref().filter(|s| s.profile == profile && s.authority_epoch == epoch)
        .context("sync session changed")?;
    Ok(session.keys.clone())
}

pub(crate) fn sync_scope(profile: &std::path::Path) -> Result<crate::transport::local::StoreScope> {
    RuntimeLibrary::with_local_sync_store(profile, false, |_, scope| Ok(scope.clone()))
}

pub fn sync_readiness(profile: &std::path::Path) -> Result<&'static str> {
    RuntimeLibrary::with_local_sync_store(profile, false, |store, scope| {
        let Some((account, address)) = store.sync_destination(scope)? else { return Ok("unbound") };
        if sync_session(profile).is_ok_and(|(_, owner, config)| owner == account && config.address == address) {
            Ok("ready")
        } else {
            Ok("locked")
        }
    })
}

/// Read routing credentials from the exact snapshot verified against the vault.
pub(crate) fn sync_session(profile: &std::path::Path)
    -> Result<(uuid::Uuid, String, crate::transport::remote::RemoteConfig)>
{
    use anyhow::Context;
    let (epoch, owner, data) = verified_snapshot(Some(profile), |session, data| {
        session.owner.clone().map(|owner| (session.authority_epoch, owner, data))
    })?.flatten().context("sync owner or credentials changed")?;
    let field = |key: &str| data[key].as_str().filter(|s| !s.trim().is_empty())
        .map(str::to_owned).context("sync login required");
    Ok((epoch, owner, crate::transport::remote::RemoteConfig {
        address: field("addr")?, token: field("token")?,
    }))
}

/// Keeps the verified keys private while a switch runs between vault checks.
pub struct ModelSwitchVault(Option<SessionKeys>, Option<LocalParent>);

impl RuntimeLibrary<'_> {
    pub(crate) fn supplied_migration_keys(profile: &std::path::Path, owner: Option<&str>) -> Result<SessionKeys> {
        let session = verified_session(profile)?.filter(|session| session.owner.as_deref() == owner)
            .context("verified migration material required")?;
        Ok(session.keys)
    }

    pub(crate) fn legacy_keys(&self) -> Result<&SessionKeys> {
        self.0.context("verified legacy Vault required")
    }

    pub(crate) fn legacy<'a>(keys: &'a SessionKeys, owner: &'a str, profile: &'a std::path::Path) -> RuntimeLibrary<'a> {
        RuntimeLibrary(Some(keys), owner, profile, None)
    }

    /// Decrypt one prepared candidate input under the live Runtime vault.
    /// This returns no key or session context to the isolate.
    pub fn open_model_switch_row(&self, stored: &crate::StoredMemory) -> Result<crate::MemoryEntry> {
        crate::MemoryEngine::open(self.legacy_keys()?, stored)
    }

    pub fn model_switch_vault(&self) -> ModelSwitchVault {
        ModelSwitchVault(self.0.cloned(), self.3.cloned())
    }
}

impl ModelSwitchVault {
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub fn with_device_space_read_only<T>(
        &self, account: &str, profile: &std::path::Path, installation: &std::path::Path, raw: &str,
        current: impl Fn() -> bool, run: impl FnOnce(&LocalStore) -> T,
    ) -> Result<Option<T>> {
        device_spaces::with_device_space_reader(&RuntimeLibrary(self.0.as_ref(), account, profile, self.1.as_ref()), installation, raw,
            current, run, LocalStore::open_read_only, false)
    }

    pub fn with_library<T>(&self, owner: &str, profile: &std::path::Path,
        run: impl FnOnce(RuntimeLibrary<'_>) -> T) -> T {
        run(RuntimeLibrary(self.0.as_ref(), owner, profile, self.1.as_ref()))
    }

    pub fn from_session(keys: SessionKeys) -> Self {
        Self(Some(keys), None)
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub fn with_device_space_store<T>(
        &self,
        target: &DeviceSpaceTarget,
        current: impl Fn() -> bool,
        run: impl FnOnce(&LocalStore) -> T,
    ) -> Result<Option<T>> {
        device_spaces::with_device_space_store_in(
            &RuntimeLibrary(self.0.as_ref(), &target.account, &target.profile, self.1.as_ref()),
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
        if self.1.is_some() {
            return store.rebuild_local_index(
                || anyhow::bail!("structured library required"), embedder, model, true, progress,
            );
        }
        store.build_index_with_progress(self.0.as_ref().context("legacy index keys required")?, embedder, model, false, progress)
    }

    pub fn build_main(
        &self,
        store: &LocalStore,
        embedder: &impl Embedder,
        target: &Selection,
        progress: impl FnMut(usize, usize) -> Result<()>,
    ) -> Result<usize> {
        store.build_candidate_index_with_progress(self.0.as_ref(), embedder, target, progress)
    }

    pub fn build_diary(
        &self,
        store: &LocalStore,
        embedder: &impl Embedder,
        check: impl FnMut() -> Result<()>,
        commit: impl FnMut(&mut dyn FnMut() -> Result<()>) -> Result<()>,
        progress: impl FnMut(usize, Option<usize>) -> Result<()>,
    ) -> Result<()> {
        crate::diary::rebuild_with_progress(store, self.0.as_ref(), embedder, check, commit, progress)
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
