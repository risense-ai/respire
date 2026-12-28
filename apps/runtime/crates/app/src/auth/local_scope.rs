//! The owner-only installation catalog is independent of the SQLite receipt.
//! Publish it last, after the selected generation and its children agree.
use super::{LocalStore, RuntimeLibrary};
use crate::{lock::LibraryLock, memory::crypto, service, transport::local::StoreScope};
use anyhow::{ensure, Context, Result};
use respire_spawn::owner_credential::LocalSpaceNamespace;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::Path};
use uuid::Uuid;

#[cfg(test)]
#[path = "device_space_scope_tests.rs"]
mod tests;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LocalParent {
    pub scope: StoreScope,
    pub installation_id: String,
    // The original Vault receipts remain in place. Bind their exact bytes and
    // verified names so a later restart needs no conversion credentials.
    pub legacy: BTreeMap<String, (String, String)>,
}

fn slot(profile: &Path) -> Result<String> {
    let bytes = serde_json::to_vec(&("respire:local-parent:v1", profile))?;
    Ok(hex::encode(&Sha256::digest(bytes)[..16]))
}

impl LocalParent {
    pub(super) fn epoch(&self) -> Result<Uuid> {
        let id = Uuid::parse_str(&self.scope.generation)?;
        ensure!(
            id.get_version_num() == 4 && id.to_string() == self.scope.generation,
            "invalid parent generation"
        );
        Ok(id)
    }

    pub(super) fn library(&self) -> RuntimeLibrary<'_> {
        RuntimeLibrary(None, &self.scope.owner, &self.scope.profile, Some(self))
    }

    pub(super) fn child(&self, raw: &str, path: &Path) -> StoreScope {
        StoreScope {
            database: path.join("onememory.db"),
            space: raw.to_owned(),
            ..self.scope.clone()
        }
    }

    pub(super) fn load(profile: &Path) -> Result<Option<(Self, Option<String>)>> {
        let root = service::main_data_dir().canonicalize()?;
        let Some(area) = LocalSpaceNamespace::open_configured(&root)? else {
            return Ok(None);
        };
        let Some(record) = area.state_record(&slot(profile)?)? else {
            return Ok(None);
        };
        let installation = area
            .existing_installation()?
            .context("missing installation")?;
        let parent: Self = serde_json::from_slice(&record)?;
        ensure!(
            parent.installation_id == Uuid::from_bytes(installation).to_string(),
            "installation changed"
        );
        let scope = &parent.scope;
        ensure!(
            scope.installation == root
                && scope.profile == profile
                && scope.space == "parent"
                && scope.database == service::database_path(profile)?
                && !scope.owner.trim().is_empty(),
            "parent selection changed"
        );
        parent.epoch()?;
        let active = parent.library().verified_active(&area, installation)?;
        Ok(Some((parent, active)))
    }

    pub(super) fn selected(profile: &Path) -> Result<Option<Self>> {
        service::validate_client_config()?;
        if service::data_dir().canonicalize()? != profile {
            return Ok(None);
        }
        Self::verified(profile)
    }

    pub(super) fn verified(profile: &Path) -> Result<Option<Self>> {
        let Some((parent, _)) = Self::load(profile)? else {
            return Ok(None);
        };
        let path = &parent.scope.database;
        respire_core_sdk::with_index_root(Some(profile), || {
            let store = LocalStore::open_read_only(path)?;
            store.verified_store_owner(&parent.scope)?;
            Ok(())
        })?;
        Ok(Some(parent))
    }

    pub(super) fn publish(
        &self,
        ownership: &LibraryLock,
        store: &LocalStore,
        area: &LocalSpaceNamespace,
        installation: [u8; 16],
        active: Option<String>,
    ) -> Result<StoreScope> {
        let profile = &self.scope.profile;
        let slot = slot(profile)?;
        ensure!(
            area.state_record(&slot)?.is_none(),
            "parent receipt already exists"
        );
        store.verified_store_owner(&self.scope)?;
        self.library()
            .initialize_space_state(area, installation, active)?;

        area.replace_state_record(&slot, &serde_json::to_vec(self)?, || {
            if area.existing_installation()? != Some(installation)
                || area.state_record(&slot)?.is_some()
                || service::data_dir().canonicalize()? != *profile
                || !ownership.protects(profile).map_err(std::io::Error::other)?
            {
                return Err(std::io::Error::other("parent authority changed"));
            }
            Ok(())
        })?;
        RuntimeLibrary::open_local_parent(ownership, store)
    }
}

impl RuntimeLibrary<'_> {
    /// Resolve the persisted owner independently of cloud session material.
    /// A damaged receipt must never fall back to a session or path identity.
    pub fn local_profile_owner(profile: &Path) -> Result<Option<String>> {
        ensure!(crate::migration::preview::pending_at(&service::main_data_dir().canonicalize()?)?.is_none(),
            "Preview migration is pending");
        Ok(LocalParent::verified(profile)?.map(|parent| parent.scope.owner))
    }

    /// Writable callers already hold the Runtime identity and execution fences.
    /// Retain the verified child receipt and lease through the local callback.
    pub fn with_local_sync_store<T>(profile: &Path, writable: bool,
        run: impl FnOnce(&LocalStore, &StoreScope) -> Result<T>) -> Result<T> {
        let open = if writable { LocalStore::open_existing } else { LocalStore::open_read_only };
        let (parent, active) = LocalParent::load(profile)?.context("missing local authority")?;
        let store = if active.is_some() {
            respire_core_sdk::with_index_root(Some(profile), ||
                LocalStore::open_read_only(&parent.scope.database))?
        } else {
            open(&parent.scope.database)?
        };
        store.require_preview_generation()?;
        store.verified_store_owner(&parent.scope)?;
        if let Some(raw) = active {
            drop(store);
            super::device_spaces::with_device_space_reader(&parent.library(),
                &parent.scope.installation, &raw, || true, |store| {
                    let database = store.database_path().context("missing child database")?;
                    let scope = parent.child(&raw, database.parent().context("missing child directory")?);
                    run(store, &scope)
                }, open, false)?.context("active child unavailable")?
        } else {
            run(&store, &parent.scope)
        }
    }

    /// Resolve the active local authority while retaining its existing receipt
    /// and lease. Call again at every dispatch; never retain a child connection.
    pub fn with_selected_local_store<T>(
        &self,
        ownership: &LibraryLock,
        parent_store: &LocalStore,
        run: impl FnOnce(&LocalStore, &StoreScope) -> Result<T>,
    ) -> Result<T> {
        let parent = self.3.context("missing local authority")?;
        ensure!(ownership.protects(&parent.scope.profile)?, "profile ownership changed");
        parent_store.verified_store_owner(&parent.scope)?;
        match self.active_device_space(ownership)? {
            None => run(parent_store, &parent.scope),
            Some(raw) => self.with_device_space_store(ownership, &raw, || true, |store| {
                let database = store.database_path().context("missing child database")?;
                let path = database.parent().context("missing child directory")?;
                let scope = parent.child(&raw, path);
                run(store, &scope)
            })?.context("active child unavailable")?,
        }
    }

    pub fn local_scope(&self) -> Option<&StoreScope> {
        self.3.map(|parent| &parent.scope)
    }

    pub(crate) fn has_bound_local_store(&self, ownership: &LibraryLock) -> Result<bool> {
        let parent = self.3.context("verified local authority required")?;
        let store = LocalStore::open_read_only(&parent.scope.database)?;
        store.require_preview_generation()?;
        if store.sync_destination(&parent.scope)?.is_some() {
            return Ok(true);
        }
        for space in self.keygen_device_spaces(ownership)? {
            let (raw, _) = space.into_legacy_alias();
            let bound = super::device_spaces::with_device_space_reader(self,
                &parent.scope.installation, &raw, || true, |store| -> Result<bool> {
                    let database = store.backup_target()?;
                    let scope = parent.child(&raw, database.parent().context("missing child directory")?);
                    Ok(store.sync_destination(&scope)?.is_some())
                }, LocalStore::open_read_only, false)?.context("local child unavailable")??;
            if bound { return Ok(true); }
        }
        Ok(false)
    }

    /// Presence is independent of database existence. A prior receipt forbids creation.
    pub fn has_local_parent(profile: &Path) -> Result<bool> {
        let profile = profile.canonicalize()?;
        let root = service::main_data_dir().canonicalize()?;
        let Some(area) = LocalSpaceNamespace::open_configured(&root)? else {
            return Ok(false);
        };
        Ok(area.state_record(&slot(&profile)?)?.is_some())
    }

    pub(super) fn catalog_key(
        &self,
        installation: [u8; 16],
        domain: &[u8],
    ) -> Result<Option<[u8; 32]>> {
        if let Some(parent) = self.3 {
            ensure!(
                parent.scope.profile == self.2
                    && parent.scope.owner == self.1
                    && parent.installation_id == Uuid::from_bytes(installation).to_string(),
                "local scope mismatch"
            );
            Ok(None)
        } else {
            Ok(Some(crypto::derive_subkey(
                &self.legacy_keys()?.urk,
                domain,
            )?))
        }
    }

    /// Only for a newly reserved Preview database under the startup lease.
    pub fn initialize_local_parent(
        ownership: &LibraryLock,
        store: &LocalStore,
    ) -> Result<StoreScope> {
        service::validate_client_config()?;
        let profile = service::data_dir().canonicalize()?;
        ensure!(
            ownership.protects(&profile)?
                && store.has_structured_records()?
                && store.catalog_counts()?.0 == 0,
            "invalid fresh parent"
        );
        let installation = service::main_data_dir().canonicalize()?;
        let database = service::database_path(&profile)?.canonicalize()?;
        ensure!(
            database.parent() == Some(profile.as_path()),
            "parent database escaped profile"
        );
        ensure!(
            store
                .database_path()
                .context("missing parent database")?
                .canonicalize()?
                == database,
            "wrong fresh parent"
        );
        let area = LocalSpaceNamespace::open(&installation)?;
        ensure!(
            area.state_record(&slot(&profile)?)?.is_none(),
            "prior parent receipt"
        );
        let candidate = Uuid::new_v4();
        let id = area.installation(&candidate.simple().to_string(), *candidate.as_bytes())?;
        let scope = StoreScope {
            installation,
            profile,
            database,
            generation: Uuid::new_v4().to_string(),
            space: "parent".into(),
            owner: "local".into(),
        };
        store.install_store_scope(&scope, None)?;
        LocalParent {
            scope,
            installation_id: Uuid::from_bytes(id).to_string(),
            legacy: BTreeMap::new(),
        }
        .publish(ownership, store, &area, id, None)
    }

    pub fn open_local_parent(ownership: &LibraryLock, store: &LocalStore) -> Result<StoreScope> {
        service::validate_client_config()?;
        let profile = service::data_dir().canonicalize()?;
        ensure!(ownership.protects(&profile)?, "parent ownership mismatch");
        let (parent, active) = LocalParent::load(&profile)?.context("local parent receipt required")?;
        store.verified_store_owner(&parent.scope)?;
        let library = parent.library();
        if let Some(raw) = active {
            library
                .with_device_space_store(ownership, &raw, || true, |_| ())?
                .context("active child unavailable")?;
        }
        Ok(parent.scope)
    }
}
