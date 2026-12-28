use super::*;
use store::Evidence;

// One active handoff per installation. Switching profiles cannot hide a partial set.
const SLOT: &str = "9ba80490daab4cddaa7c6201b548abe5";

pub(super) struct Location {
    pub root: PathBuf,
    pub profile: PathBuf,
}
impl Location {
    pub fn current(lock: &LibraryLock) -> Result<Self> {
        service::validate_client_config()?;
        let root = service::main_data_dir().canonicalize()?;
        let profile = service::data_dir().canonicalize()?;
        ensure!(lock.protects(&profile)?, "library lease changed");
        Ok(Self { root, profile })
    }
    pub fn guard_root(&self) -> Result<Option<LibraryLock>> {
        crate::snapshot::ensure_no_incomplete_restore(&self.profile)?;
        (self.root != self.profile)
            .then(|| LibraryLock::try_acquire(&self.root))
            .transpose()
    }
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
pub(super) enum Phase {
    Converting,
    Publishing,
    RollingBack,
    Restored,
    Complete,
}
impl Phase {
    pub fn pending(&self) -> bool {
        !matches!(self, Self::Restored | Self::Complete)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Journal {
    pub phase: Phase,
    pub scope: StoreScope,
    pub request: String,
    pub session: String,
    aliases: BTreeMap<String, String>,
    selected: Option<String>,
    destination: Option<String>,
    installation: [u8; 16],
    slot: String,
    state: String,
    claims: BTreeMap<String, String>,
    pub stores: BTreeMap<String, Evidence>,
}

fn state(area: &LocalSpaceNamespace, slot: &str) -> Result<String> {
    Ok(digest(serde_json::to_vec(&area.state_record(slot)?)?))
}

impl Journal {
    pub fn read(area: &LocalSpaceNamespace) -> Result<Option<Self>> {
        let Some(bytes) = area.state_record(SLOT)? else {
            return Ok(None);
        };
        let (hash, body): (String, Self) = serde_json::from_slice(&bytes)?;
        ensure!(
            digest(serde_json::to_vec(&body)?) == hash
                && body.scope.space == "parent"
                && body.stores.contains_key("parent")
                && body.aliases.keys().eq(body.claims.keys())
                && body
                    .selected
                    .as_ref()
                    .is_none_or(|id| body.claims.contains_key(id))
                && body.stores.len() == body.claims.len() + 1
                && body
                    .claims
                    .keys()
                    .all(|id| id.starts_with("local-") && body.stores.contains_key(id)),
            "invalid migration journal"
        );
        Ok(Some(body))
    }
    pub fn save(&self, area: &LocalSpaceNamespace) -> Result<()> {
        let hash = digest(serde_json::to_vec(self)?);
        area.replace_state_record(SLOT, &serde_json::to_vec(&(hash, self))?, || {
            if area.existing_installation()? != Some(self.installation) {
                return Err(std::io::Error::other("migration installation changed"));
            }
            Ok(())
        })?;
        Ok(())
    }
    pub fn begin(
        lock: &LibraryLock,
        location: &Location,
        area: &LocalSpaceNamespace,
        request: &PreviewMigration<'_>,
        library: &RuntimeLibrary<'_>,
        owner: &str,
        session: String,
        fingerprint: String,
    ) -> Result<Self> {
        let candidate = Uuid::new_v4();
        let installation = match area.existing_installation()? {
            Some(id) => id,
            None => {
                ensure!(
                    area.candidates()?.is_empty() && request.aliases.is_empty(),
                    "missing legacy installation"
                );
                area.installation(&candidate.simple().to_string(), *candidate.as_bytes())?
            }
        };
        let (slot, claims) = library.migration_claims(
            lock,
            area,
            installation,
            request.aliases,
            request.selected,
        )?;
        let database = service::database_path(&location.profile)?;
        ensure!(
            database.canonicalize()? == database,
            "legacy database changed"
        );
        let scope = StoreScope {
            installation: location.root.clone(),
            profile: location.profile.clone(),
            database,
            generation: Uuid::new_v4().to_string(),
            space: "parent".into(),
            owner: owner.into(),
        };
        let mut journal = Self {
            phase: Phase::Converting,
            scope,
            session,
            aliases: request.aliases.clone(),
            selected: request.selected.map(str::to_owned),
            destination: request.destination.map(str::to_owned),
            request: fingerprint,
            installation,
            state: state(area, &slot)?,
            slot,
            claims,
            stores: BTreeMap::new(),
        };
        let mut bytes = 0u64;
        for raw in journal.members() {
            let path = journal.path(area, &raw)?;
            let _lease = journal.acquire(&raw, &path)?;
            let (evidence, size) = Evidence::legacy(&path)?;
            bytes = bytes.checked_add(size).context("backup size overflow")?;
            journal.stores.insert(raw, evidence);
        }
        ensure!(
            bytes <= request.backup_budget,
            "insufficient migration backup budget"
        );
        // Reserve room for every backup leaf and conversion proof in the native record.
        ensure!(
            serde_json::to_vec(&journal)?.len() + 256 * journal.stores.len() + 128 <= 262_144,
            "migration journal capacity exceeded"
        );
        journal.verify(lock, area, location)?;
        journal.save(area)?;
        Ok(journal)
    }
    pub fn members(&self) -> Vec<String> {
        self.claims
            .keys()
            .cloned()
            .chain(std::iter::once("parent".to_owned()))
            .collect()
    }
    pub fn verify_claims(
        &self,
        lock: &LibraryLock,
        area: &LocalSpaceNamespace,
        request: &PreviewMigration<'_>,
        lib: &RuntimeLibrary<'_>,
    ) -> Result<()> {
        let (slot, claims) = lib.migration_claims(
            lock,
            area,
            self.installation,
            request.aliases,
            request.selected,
        )?;
        ensure!(
            slot == self.slot && claims == self.claims,
            "legacy claims changed"
        );
        Ok(())
    }
    pub fn verify(
        &self,
        lock: &LibraryLock,
        area: &LocalSpaceNamespace,
        location: &Location,
    ) -> Result<()> {
        let current = Location::current(lock)?;
        ensure!(
            self.scope.installation == location.root
                && self.scope.profile == location.profile
                && current.root == location.root
                && current.profile == location.profile
                && service::database_path(&location.profile)? == self.scope.database
                && area.existing_installation()? == Some(self.installation)
                && digest(std::fs::read(location.profile.join("session.json"))?) == self.session
                && state(area, &self.slot)? == self.state,
            "migration authority changed"
        );
        Ok(())
    }
    pub fn path(&self, area: &LocalSpaceNamespace, raw: &str) -> Result<PathBuf> {
        if raw == "parent" {
            return Ok(self.scope.database.clone());
        }
        let hash = self.claims.get(raw).context("unknown legacy space")?;
        let leaf = raw.strip_prefix("local-").context("invalid space name")?;
        area.with_library_receipt(
            leaf,
            |bytes| digest(bytes) == *hash,
            |dir| dir.join("onememory.db"),
        )?
        .context("missing or changed device claim")
    }
    pub fn acquire(&self, raw: &str, path: &Path) -> Result<Option<LibraryLock>> {
        ensure!(
            path.canonicalize()? == path,
            "migration database path changed"
        );
        if raw == "parent" {
            return Ok(None);
        }
        Ok(Some(LibraryLock::try_acquire_device_space(
            path.parent().context("missing child directory")?,
        )?))
    }
    pub fn scope_for(&self, raw: &str, path: &Path) -> StoreScope {
        StoreScope {
            database: path.into(),
            space: raw.to_owned(),
            ..self.scope.clone()
        }
    }
    pub fn destination_for(&self, raw: &str) -> Option<&str> {
        if raw == "parent" {
            self.destination.as_deref()
        } else {
            None
        }
    }
    pub fn publish(
        &mut self,
        lock: &LibraryLock,
        area: &LocalSpaceNamespace,
        location: &Location,
        check: &dyn Fn() -> Result<()>,
    ) -> Result<StoreScope> {
        self.verify(lock, area, location)?;
        ensure!(
            matches!(self.phase, Phase::Publishing | Phase::Converting),
            "migration cannot publish"
        );
        for raw in self.members() {
            let path = self.path(area, &raw)?;
            let _lease = self.acquire(&raw, &path)?;
            ensure!(
                self.stores[&raw].converted(
                    &path,
                    &self.scope_for(&raw, &path),
                    self.destination_for(&raw)
                )?,
                "incomplete conversion"
            );
        }
        self.phase = Phase::Publishing;
        self.save(area)?;
        let published = RuntimeLibrary::has_local_parent(&self.scope.profile)?;
        let mut legacy = BTreeMap::new();
        let mut parent_store = None;
        for raw in self.members() {
            check()?;
            let path = self.path(area, &raw)?;
            let _lease = self.acquire(&raw, &path)?;
            let scope = self.scope_for(&raw, &path);
            let destination = self.destination_for(&raw);

            let store = respire_core_sdk::with_index_root(path.parent(), || {
                let store = LocalStore::open_preview(&path)?;
                if !published {
                    store.install_store_scope(&scope, destination)?;
                }
                store.verified_store_owner(&scope)?;
                Ok(store)
            })?;
            if raw == "parent" {
                parent_store = Some(store);
            } else {
                legacy.insert(
                    raw.clone(),
                    (
                        self.claims[&raw].clone(),
                        self.aliases
                            .get(&raw)
                            .context("missing verified alias")?
                            .clone(),
                    ),
                );
            }
        }
        let store = parent_store.context("missing converted parent")?;
        respire_core_sdk::set_index_root(&self.scope.profile)?;
        self.verify(lock, area, location)?;
        check()?;
        for raw in self.members() {
            self.path(area, &raw)?;
        }
        let scope = RuntimeLibrary::publish_migration_selection(
            lock,
            &store,
            self.scope.clone(),
            area,
            self.installation,
            legacy,
            self.selected.clone(),
        )?;
        #[cfg(test)]
        check()?;
        self.phase = Phase::Complete;
        self.save(area)?;
        Ok(scope)
    }
}
