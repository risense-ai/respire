//! Publish only from a verified legacy library while migration owns the
//! profile and has quiesced its workers. The journal supplies the generation.
use super::super::LocalParent;
use super::*;
use crate::transport::local::StoreScope;
use std::collections::BTreeMap;

impl RuntimeLibrary<'_> {
    /// Pin the exact legacy state slot and each authorized receipt before DDL.
    pub(crate) fn migration_claims(
        &self,
        ownership: &LibraryLock,
        area: &LocalSpaceNamespace,
        installation: [u8; 16],
        aliases: &BTreeMap<String, String>,
        selected: Option<&str>,
    ) -> Result<(String, BTreeMap<String, String>)> {
        self.legacy_keys()?;
        let observed: BTreeMap<_, _> = self
            .list_device_spaces(ownership)?
            .into_iter()
            .map(|space| (space.id, space.name))
            .collect();
        ensure!(
            observed == *aliases
                && self.active_device_space(ownership)?.as_deref() == selected
                && selected.is_none_or(|id| aliases.contains_key(id)),
            "legacy selection changed"
        );
        let ((slot, _), state) = self.read_space_state(area, installation)?;
        // Retirement moves a directory away but can leave its old alias behind.
        // A still-present named directory must have a verifiable claim.
        for candidate in area.candidates()? {
            let raw = format!("local-{candidate}");
            ensure!(
                !state.names.contains_key(&raw) || aliases.contains_key(&raw),
                "unverified named legacy space"
            );
        }
        let key = self.catalog_key(installation, DOMAIN)?;
        let mut claims = BTreeMap::new();
        for raw in aliases.keys() {
            let id = id_from_path(raw).context("invalid legacy child")?;
            let receipt = area
                .receipt(&id.simple().to_string())?
                .context("missing legacy claim")?;
            self.verify_device_space(&receipt, installation, &key, id)
                .context("changed legacy claim")?;
            claims.insert(raw.clone(), hex::encode(Sha256::digest(receipt)));
        }
        Ok((slot, claims))
    }

    /// Recovery has already rechecked every converted database and legacy claim.
    pub(crate) fn publish_migration_selection(
        ownership: &LibraryLock,
        store: &LocalStore,
        scope: StoreScope,
        area: &LocalSpaceNamespace,
        installation: [u8; 16],
        legacy: BTreeMap<String, (String, String)>,
        selected: Option<String>,
    ) -> Result<StoreScope> {
        let parent = LocalParent {
            scope,
            installation_id: Uuid::from_bytes(installation).to_string(),
            legacy,
        };
        if Self::has_local_parent(&parent.scope.profile)? {
            let current = Self::open_local_parent(ownership, store)?;
            ensure!(current == parent.scope, "published generation differs");
            let (disk, active) = LocalParent::load(&current.profile)?.context("missing published parent")?;
            ensure!(
                disk.legacy == parent.legacy
                    && active == selected,
                "published catalog changed"
            );
            return Ok(current);
        }
        parent.publish(ownership, store, area, installation, selected)
    }

    #[cfg(test)]
    pub(crate) fn publish_upgraded_parent(
        &self,
        ownership: &LibraryLock,
        store: &LocalStore,
        generation: Uuid,
        aliases: &BTreeMap<String, String>,
        selected: Option<&str>,
        destination: Option<&str>,
    ) -> Result<StoreScope> {
        self.legacy_keys()?;
        service::validate_client_config()?;
        ensure!(
            self.3.is_none()
                && self.2 == service::data_dir().canonicalize()?
                && generation.get_version_num() == 4,
            "invalid legacy handoff"
        );
        let installation = self.device_space_installation(ownership)?;
        let database = service::database_path(self.2)?.canonicalize()?;
        ensure!(
            store
                .database_path()
                .context("missing parent")?
                .canonicalize()?
                == database
                && store.has_structured_records()?,
            "wrong upgraded parent"
        );
        let scope = StoreScope {
            installation,
            profile: self.2.to_owned(),
            database,
            generation: generation.to_string(),
            space: "parent".into(),
            owner: self.1.into(),
        };
        let observed: BTreeMap<_, _> = self
            .list_device_spaces(ownership)?
            .into_iter()
            .map(|space| (space.id, space.name))
            .collect();
        ensure!(
            observed == *aliases
                && self.active_device_space(ownership)?.as_deref() == selected
                && selected.is_none_or(|raw| aliases.contains_key(raw)),
            "legacy selection changed"
        );
        let published = Self::has_local_parent(self.2)?;
        if published {
            ensure!(
                Self::open_local_parent(ownership, store)? == scope,
                "previous generation differs"
            );
        }
        let area = LocalSpaceNamespace::open(&scope.installation)?;
        let candidate = Uuid::new_v4();
        let installation =
            area.installation(&candidate.simple().to_string(), *candidate.as_bytes())?;
        let key = self.catalog_key(installation, DOMAIN)?;
        let mut parent = LocalParent {
            scope,
            installation_id: Uuid::from_bytes(installation).to_string(),
            legacy: BTreeMap::new(),
        };
        for (raw, name) in aliases {
            let id = id_from_path(raw).context("invalid legacy child")?;
            let leaf = id.simple().to_string();
            let receipt = area.receipt(&leaf)?.context("missing legacy claim")?;
            self.verify_device_space(&receipt, installation, &key, id)
                .context("changed legacy claim")?;
            area.with_library_receipt(
                &leaf,
                |current| current == receipt,
                |path| -> Result<()> {
                    let _lease = lease::acquire(path, true)?;
                    let scope = parent.child(raw, path);
                    respire_core_sdk::with_index_root(Some(path), || {
                        let child = LocalStore::open_preview(&scope.database)?;
                        if !published {
                            child.install_store_scope(&scope, None)?;
                        }
                        child.verified_store_owner(&scope)?;
                        Ok::<_, anyhow::Error>(())
                    })
                },
            )?
            .context("legacy claim lost")??;
            parent.legacy.insert(
                raw.clone(),
                (hex::encode(Sha256::digest(receipt)), name.clone()),
            );
        }
        store.install_store_scope(&parent.scope, destination)?;
        if published {
            let current = LocalParent::selected(self.2)?.context("parent receipt lost")?;
            ensure!(
                current.scope == parent.scope
                    && current.legacy == parent.legacy
                    && current.library().active_device_space(ownership)?.as_deref() == selected,
                "handoff identity changed"
            );
            return Ok(current.scope);
        }
        parent.publish(
            ownership,
            store,
            &area,
            installation,
            selected.map(str::to_owned),
        )
    }
}
