//! Preview private recovery under the original installation and ownership lease.
use super::*;
use crate::SessionKeys;
use crate::transport::local::PreviewBinding;
use std::collections::BTreeMap;

#[cfg(test)]
#[path = "device_rollback_tests.rs"]
mod preview_recovery;

#[derive(PartialEq)]
pub struct DeviceRollback {
    installation: [u8; 16],
    state: Option<Vec<u8>>,
    claims: BTreeMap<String, Vec<u8>>,
}

impl RuntimeLibrary<'_> {
    /// Retain the original sealed selection, aliases and claims in private custody.
    pub fn preview_device_rollback(&self, ownership: &LibraryLock) -> Result<DeviceRollback> {
        let area = LocalSpaceNamespace::open_existing(&self.device_space_installation(ownership)?)?
            .context("missing private space catalog")?;
        let installation = area
            .existing_installation()?
            .context("missing installation")?;
        let ((slot, _), _) = self.read_space_state(&area, installation)?;
        let state = area.state_record(&slot)?;
        let active = self.active_device_space(ownership)?;
        let mut claims = BTreeMap::new();
        let key = self.catalog_key(installation, DOMAIN)?;
        for space in self.list_device_spaces(ownership)? {
            let id = id_from_path(&space.id).context("invalid space identity")?;
            let receipt = area
                .receipt(&id.simple().to_string())?
                .context("missing claim")?;
            self.verify_device_space(&receipt, installation, &key, id)
                .context("invalid claim")?;
            claims.insert(space.id, receipt);
        }
        ensure!(
            active.is_none_or(|id| claims.contains_key(&id)),
            "missing active child"
        );
        Ok(DeviceRollback {
            installation,
            state,
            claims,
        })
    }

    /// Caller has frozen the full scope set. Compare every private candidate
    /// against its claimed database, never a caller-selected current path.
    pub fn verify_preview_device_rollback(
        &self,
        ownership: &LibraryLock,
        original: &DeviceRollback,
        parent: &Path,
        parent_binding: PreviewBinding<'_>,
        children: &BTreeMap<String, PathBuf>,
        convert_receipts: impl Fn(&rusqlite::Transaction<'_>, &SessionKeys) -> Result<()>,
    ) -> Result<()> {
        ensure!(
            original.claims.keys().eq(children.keys()) && !children.is_empty(),
            "incomplete private recovery set"
        );
        ensure!(
            self.preview_device_rollback(ownership)? == *original,
            "device ownership or selection changed"
        );
        LocalStore::verify_preview_downgrade(
            &service::database_path(self.2)?,
            parent,
            self.legacy_keys()?,
            parent_binding,
            &convert_receipts,
        )?;
        let area = LocalSpaceNamespace::open_existing(&self.device_space_installation(ownership)?)?
            .context("missing private space catalog")?;
        for (raw, image) in children {
            let id = id_from_path(raw).context("invalid child identity")?;
            area.with_library_receipt(
                &id.simple().to_string(),
                |receipt| original.claims[raw] == receipt,
                |path| {
                    let _lease = lease::acquire(path, true)?;
                    LocalStore::verify_preview_downgrade(
                        &path.join("onememory.db"),
                        image,
                        self.legacy_keys()?,
                        PreviewBinding::Device,
                        &convert_receipts,
                    )
                },
            )?
            .context("missing private child or claim")??;
        }
        ensure!(
            self.preview_device_rollback(ownership)? == *original,
            "private recovery set changed"
        );
        Ok(())
    }
}
