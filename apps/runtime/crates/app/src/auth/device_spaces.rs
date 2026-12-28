use super::RuntimeLibrary;
use crate::transport::MemoryTransport;
use crate::{lock::LibraryLock, memory::crypto, service, transport::local::LocalStore};
use anyhow::{ensure, Context, Result};
use respire_spawn::owner_credential::LocalSpaceNamespace;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;

#[path = "device_space_lease.rs"]
mod lease;
#[path = "device_space_promotion.rs"]
mod promotion;
#[path = "device_space_state.rs"]
mod state;
#[cfg(test)]
#[path = "device_rollback.rs"]
mod rollback;
pub use state::{DeviceSpacePatch, DeviceSpaceRetirement};

const DOMAIN: &[u8] = b"rsrs:device-local-space-owner:1";
const LIMIT: usize = 4096;
const CATALOG_LIMIT: usize = 256;
const LOCK_WAIT: Duration = Duration::from_millis(150);

#[derive(Clone)]
pub struct DeviceSpaceTarget {
    pub(super) installation: PathBuf,
    pub(super) profile: PathBuf,
    pub(super) account: String,
    pub(super) raw: String,
}

#[derive(Serialize)]
pub struct DeviceSpace {
    id: String,
    name: String,
    role: &'static str,
    active: bool,
}

impl DeviceSpace {
    pub(crate) fn into_legacy_alias(self) -> (String, String) {
        (self.id, self.name)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Claim {
    version: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    generation: Option<String>,
    installation: String,
    profile: PathBuf,
    account: String,
    space: String,
    name: String,
}

#[derive(Debug)]
pub struct DeviceSpaceAuthorityChanged;

impl std::fmt::Display for DeviceSpaceAuthorityChanged {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        output.write_str("local space authority changed")
    }
}

impl std::error::Error for DeviceSpaceAuthorityChanged {}

pub fn valid_device_space_name(name: &str) -> bool {
    !name.trim().is_empty() && name.len() <= 200 && !name.chars().any(char::is_control)
}

fn id_from_path(raw: &str) -> Option<Uuid> {
    let leaf = raw.strip_prefix("local-")?;
    let id = Uuid::parse_str(leaf).ok()?;
    (id.get_version_num() == 4 && id.simple().to_string() == leaf).then_some(id)
}

fn item(id: Uuid, name: String) -> DeviceSpace {
    DeviceSpace {
        id: format!("local-{}", id.simple()),
        name,
        role: "owner",
        active: false,
    }
}

impl RuntimeLibrary<'_> {
    fn device_space_installation(&self, ownership: &LibraryLock) -> Result<PathBuf> {
        ensure!(
            ownership.protects(self.2)?,
            "selected library ownership changed"
        );
        let root = service::main_data_dir().canonicalize()?;
        if let Some(parent) = self.3 {
            ensure!(
                root == parent.scope.installation
                    && self.2 == parent.scope.profile
                    && self.1 == parent.scope.owner,
                "local authority changed"
            );
            let area =
                LocalSpaceNamespace::open_existing(&root)?.context("missing local catalog")?;
            let installation = area
                .existing_installation()?
                .context("missing installation")?;
            ensure!(
                parent.installation_id == Uuid::from_bytes(installation).to_string(),
                "installation changed"
            );
        }
        Ok(root)
    }

    pub fn create_device_space(
        &self,
        ownership: &LibraryLock,
        name: String,
        confirm_current: impl Fn() -> bool,
        admit: impl FnOnce() -> bool,
    ) -> Result<DeviceSpace> {
        ensure!(valid_device_space_name(&name), "invalid local space name");
        if !confirm_current() {
            return Err(DeviceSpaceAuthorityChanged.into());
        }
        let installation = self.device_space_installation(ownership)?;
        let area = LocalSpaceNamespace::open(&installation)?;
        ensure!(
            area.candidates()?.len() < CATALOG_LIMIT,
            "device local space capacity reached"
        );
        let candidate = Uuid::new_v4();
        let owned_installation =
            area.installation(&candidate.simple().to_string(), *candidate.as_bytes())?;
        let id = Uuid::new_v4();
        let child = area.fresh(&id.simple().to_string())?;
        let path = child.path().canonicalize()?;
        ensure!(path == child.path(), "local space path changed");

        respire_core_sdk::with_index_root(Some(&path), || {
            let child_lock = LibraryLock::acquire(&path, LOCK_WAIT)?;
            ensure!(
                child_lock.protects(&path)?,
                "local space library ownership changed"
            );
            let database = path.join("onememory.db");
            let store = if self.3.is_some() {
                LocalStore::create_preview(&database)?
            } else {
                LocalStore::open(&database)?
            };
            ensure!(
                store.all(true)?.is_empty(),
                "device local space cannot adopt existing data",
            );
            let library_id = store.resident_library_id()?;
            drop(store);
            let claim = Claim {
                version: 1,
                generation: self.local_scope().map(|scope| scope.generation.clone()),
                installation: Uuid::from_bytes(owned_installation).to_string(),
                profile: self.2.to_owned(),
                account: self.1.to_owned(),
                space: id.to_string(),
                name: name.clone(),
            };
            let bytes = serde_json::to_vec(&claim)?;
            ensure!(
                bytes.len() <= LIMIT,
                "device local space metadata is oversized"
            );
            let key = self.catalog_key(owned_installation, DOMAIN)?;
            let receipt = encode_catalog(&key, bytes)?;
            // Windows requires staged SQLite children to be closed before the
            // native directory move. The serving profile stays fenced.
            drop(child_lock);
            let published = child.publish(&receipt, |staged| {
                if !confirm_current() || !admit() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied, DeviceSpaceAuthorityChanged));
                }
                if let Some(parent) = self.3 {
                    let prepare = || -> Result<()> {
                        let _lease = lease::acquire(staged.path(), true)?;
                        let scope = parent.child(&format!("local-{}", id.simple()),
                            &staged.publication_path()?);
                        let store = LocalStore::open_existing_device_space(&database)?;
                        store.require_preview_generation()?;
                        ensure!(store.resident_library_id()? == library_id, "staged child changed");
                        store.install_staged_store_scope(&scope, staged)
                    };
                    prepare().map_err(std::io::Error::other)?;
                }
                if !confirm_current() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied, DeviceSpaceAuthorityChanged));
                }
                Ok(())
            });
            crate::transport::local::invalidate_status_snapshot();
            published?;
            Ok(item(id, name))
        })
    }

    pub fn list_device_spaces(&self, ownership: &LibraryLock) -> Result<Vec<DeviceSpace>> {
        self.list_device_spaces_in(ownership, false)
    }

    pub(super) fn keygen_device_spaces(&self, ownership: &LibraryLock) -> Result<Vec<DeviceSpace>> {
        self.list_device_spaces_in(ownership, true)
    }

    fn list_device_spaces_in(&self, ownership: &LibraryLock, complete: bool) -> Result<Vec<DeviceSpace>> {
        let Some(area) =
            LocalSpaceNamespace::open_existing(&self.device_space_installation(ownership)?)?
        else {
            return Ok(Vec::new());
        };
        let Some(installation) = area.existing_installation()? else {
            return Ok(Vec::new());
        };
        let key = self.catalog_key(installation, DOMAIN)?;
        let state = self.read_space_state(&area, installation)?.1;
        let mut result = Vec::new();
        for candidate in area.candidates()? {
            let id = Uuid::parse_str(&candidate).context("invalid local space candidate")?;
            if id.get_version_num() != 4 {
                ensure!(!complete, "unclassified local space candidate");
                continue;
            }
            if let Some(mut found) = self.read_device_space(&area, installation, &key, id)? {
                state.project(&mut found);
                result.push(found);
            } else if complete {
                // Listing may hide unknown claims. Destructive key replacement
                // may exclude a candidate only with verified foreign ownership.
                let receipt = area.receipt(&candidate)?.context("missing local space claim")?;
                let claim: Claim = serde_json::from_slice(&decode_catalog(&key, &receipt, LIMIT)?)?;
                ensure!(claim.profile != self.2 && claim.profile.canonicalize()? == claim.profile,
                    "unclassified local space owner");
                let (foreign, _) = super::LocalParent::load(&claim.profile)?
                    .context("unverified foreign local parent")?;
                ensure!(foreign.library().verify_device_space(&receipt, installation, &key, id).is_some(),
                    "unverified foreign local space");
                respire_core_sdk::with_index_root(Some(&claim.profile), || -> Result<()> {
                    let store = LocalStore::open_read_only(&foreign.scope.database)?;
                    store.require_preview_generation()?;
                    store.verified_store_owner(&foreign.scope)?;
                    Ok(())
                })?;
                with_device_space_reader(&foreign.library(), &foreign.scope.installation,
                    &format!("local-{}", id.simple()), || true, |_| (),
                    LocalStore::open_read_only, false)?.context("unverified foreign child store")?;
            }
        }
        Ok(result)
    }

    pub fn get_device_space(
        &self,
        ownership: &LibraryLock,
        raw: &str,
    ) -> Result<Option<DeviceSpace>> {
        let Some(id) = id_from_path(raw) else {
            return Ok(None);
        };
        let Some(area) =
            LocalSpaceNamespace::open_existing(&self.device_space_installation(ownership)?)?
        else {
            return Ok(None);
        };
        let Some(installation) = area.existing_installation()? else {
            return Ok(None);
        };
        let key = self.catalog_key(installation, DOMAIN)?;
        let Some(mut found) = self.read_device_space(&area, installation, &key, id)? else {
            return Ok(None);
        };
        self.read_space_state(&area, installation)?
            .1
            .project(&mut found);
        Ok(Some(found))
    }

    pub fn device_space_target(
        &self,
        ownership: &LibraryLock,
        raw: &str,
    ) -> Result<DeviceSpaceTarget> {
        Ok(DeviceSpaceTarget {
            installation: self.device_space_installation(ownership)?,
            profile: self.2.to_path_buf(),
            account: self.1.to_owned(),
            raw: raw.to_owned(),
        })
    }

    /// Resolve and hold a committed device-local library, without changing
    /// the active profile or retaining Core index state on this thread.
    pub fn with_device_space_store<T>(
        &self,
        ownership: &LibraryLock,
        raw: &str,
        current: impl Fn() -> bool,
        run: impl FnOnce(&LocalStore) -> T,
    ) -> Result<Option<T>> {
        with_device_space_store_in(
            self,
            &self.device_space_installation(ownership)?,
            raw,
            current,
            run,
            false,
        )
    }

    fn read_device_space(
        &self,
        area: &LocalSpaceNamespace,
        installation: [u8; 16],
        key: &Option<[u8; 32]>,
        id: Uuid,
    ) -> Result<Option<DeviceSpace>> {
        let Some(receipt) = area.receipt(&id.simple().to_string())? else {
            return Ok(None);
        };
        Ok(self.verify_device_space(&receipt, installation, key, id))
    }

    pub(super) fn verify_device_space(
        &self,
        receipt: &[u8],
        installation: [u8; 16],
        key: &Option<[u8; 32]>,
        id: Uuid,
    ) -> Option<DeviceSpace> {
        if let Some((digest, name)) = self
            .3
            .and_then(|parent| parent.legacy.get(&format!("local-{}", id.simple())))
        {
            return (hex::encode(Sha256::digest(receipt)) == *digest)
                .then(|| item(id, name.clone()));
        }
        verify_device_space_claim(receipt, installation, key, self, id)
    }
}

pub(super) fn with_device_space_store_in<T>(
    library: &RuntimeLibrary<'_>,
    installation_dir: &Path,
    raw: &str,
    current: impl Fn() -> bool,
    run: impl FnOnce(&LocalStore) -> T,
    exclusive: bool,
) -> Result<Option<T>> {
    with_device_space_reader(
        library,
        installation_dir,
        raw,
        current,
        run,
        LocalStore::open_existing_device_space,
        exclusive,
    )
}

pub(super) fn with_device_space_reader<T>(
    library: &RuntimeLibrary<'_>,
    installation_dir: &Path,
    raw: &str,
    current: impl Fn() -> bool,
    run: impl FnOnce(&LocalStore) -> T,
    open: fn(&Path) -> Result<LocalStore>,
    exclusive: bool,
) -> Result<Option<T>> {
    let Some(id) = id_from_path(raw) else {
        return Ok(None);
    };
    let Some(area) = LocalSpaceNamespace::open_existing(installation_dir)? else {
        return Ok(None);
    };
    let Some(installation) = area.existing_installation()? else {
        return Ok(None);
    };
    let key = library.catalog_key(installation, DOMAIN)?;
    if let Some(parent) = library.3 {
        ensure!(
            parent.scope.installation == installation_dir,
            "device installation changed"
        );
    }
    let candidate = id.simple().to_string();
    area.with_library_receipt(
        &candidate,
        |receipt| {
            library
                .verify_device_space(receipt, installation, &key, id)
                .is_some()
        },
        |path| {
            if !current() {
                return Err(DeviceSpaceAuthorityChanged.into());
            }
            ensure!(
                path.canonicalize()? == path,
                "device local library path changed"
            );
            let _lease = lease::acquire(path, exclusive)?;
            respire_core_sdk::with_index_root(Some(path), || {
                let store = open(&path.join("onememory.db"))?;
                if let Some(parent) = library.3 {
                    store.require_preview_generation()?;
                    store.verified_store_owner(&parent.child(raw, path))?;
                }
                if !current() {
                    return Err(DeviceSpaceAuthorityChanged.into());
                }
                Ok(run(&store))
            })
        },
    )?
    .transpose()
}

fn verify_device_space_claim(
    receipt: &[u8],
    installation: [u8; 16],
    key: &Option<[u8; 32]>,
    library: &RuntimeLibrary<'_>,
    id: Uuid,
) -> Option<DeviceSpace> {
    let bytes = decode_catalog(key, receipt, LIMIT).ok()?;
    let Ok(claim) = serde_json::from_slice::<Claim>(&bytes) else {
        return None;
    };
    (claim.version == 1
        && claim.installation == Uuid::from_bytes(installation).to_string()
        && claim.profile == library.2
        && claim.generation.as_deref()
            == library.local_scope().map(|scope| scope.generation.as_str())
        && claim.account == library.1
        && claim.space == id.to_string()
        && valid_device_space_name(&claim.name))
    .then(|| item(id, claim.name))
}

// Only the shipped legacy format uses Vault envelopes. Preview uses the
// owner-only native namespace. Never infer the format from untrusted bytes.
fn encode_catalog(key: &Option<[u8; 32]>, bytes: Vec<u8>) -> Result<Vec<u8>> {
    match key {
        Some(key) => Ok(serde_json::to_vec(&crypto::encrypt_bytes(key, &bytes)?)?),
        None => Ok(bytes),
    }
}

fn decode_catalog(key: &Option<[u8; 32]>, record: &[u8], limit: usize) -> Result<Vec<u8>> {
    let bytes = if let Some(key) = key {
        let [nonce, sealed] = serde_json::from_slice::<[String; 2]>(record)?;
        ensure!(
            nonce.len() == 24 && sealed.len() <= 2 * (limit + 16),
            "invalid private space envelope"
        );
        crypto::decrypt_bytes(key, &sealed, &nonce)?
    } else {
        record.to_vec()
    };
    ensure!(bytes.len() <= limit, "oversized space record");
    Ok(bytes)
}
