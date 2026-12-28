//! Preview migration runs on the quiesced dispatcher under its existing parent lease.
//! A private installation journal spans SQLite commits and final catalog publication.
use crate::{
    auth::RuntimeLibrary,
    lock::LibraryLock,
    login_transaction, service,
    transport::local::{LocalStore, StoreScope},
    SessionKeys,
};
use anyhow::{ensure, Context, Result};
use respire_protocol::{host_control::HostAuthSessionMaterial, HostAuthIdentity};
use respire_spawn::owner_credential::LocalSpaceNamespace;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
use uuid::Uuid;

#[path = "preview_journal.rs"]
mod journal;
#[path = "preview_selected.rs"]
mod selected;
#[path = "preview_store.rs"]
mod store;
use journal::{Journal, Location, Phase};
#[cfg(test)]
#[path = "preview_tests.rs"]
mod tests;

/// Evidence from the confirmed legacy selection. Supply a total remaining backup
/// budget after reserving conversion and journal space. Only independently proven
/// pre-capture IDs belong in uncaptured, keyed by parent or the full device ID.
#[derive(Serialize)]
pub struct PreviewMigration<'a> {
    pub installation: &'a Path,
    pub profile: &'a Path,
    pub identity: &'a HostAuthIdentity,
    pub aliases: &'a BTreeMap<String, String>,
    pub selected: Option<&'a str>,
    pub destination: Option<&'a str>,
    pub epoch: Option<&'a str>,
    pub uncaptured: &'a BTreeMap<String, Vec<String>>,
    #[serde(skip)]
    pub backup_budget: u64,
}

impl PreviewMigration<'_> {
    fn verify(&self, location: &Location) -> Result<(serde_json::Value, String)> {
        ensure!(
            self.profile == location.profile && self.installation == location.root,
            "legacy location changed"
        );
        ensure!(
            self.uncaptured
                .keys()
                .all(|id| id == "parent" || self.aliases.contains_key(id)),
            "unknown pre-capture scope"
        );
        login_transaction::verify_locked_auth_identity(
            self.installation,
            self.profile,
            self.identity,
        )?;
        let bytes = std::fs::read(self.profile.join("session.json"))?;
        let session: serde_json::Value = serde_json::from_slice(&bytes)?;
        let expected = match self.identity {
            HostAuthIdentity::Bound { session_sha256, .. } => session_sha256,
            HostAuthIdentity::Unbound { session_sha256, .. } => {
                ensure!(
                    self.destination.is_none()
                        && self.aliases.is_empty()
                        && session.get("user").is_none(),
                    "ambiguous offline identity"
                );
                session_sha256
            }
            HostAuthIdentity::Absent => anyhow::bail!("missing legacy identity"),
        };
        ensure!(digest(bytes) == *expected, "legacy session changed");
        let address = match session.get("addr") {
            None => None,
            Some(value) => {
                Some(value.as_str().context("invalid legacy address")?).filter(|s| !s.is_empty())
            }
        };
        ensure!(
            address == self.destination
                && self.destination.is_none_or(|s| !s.trim().is_empty())
                && self
                    .epoch
                    .is_none_or(|epoch| self.destination.is_some() && !epoch.is_empty()),
            "legacy binding changed"
        );
        Ok((session, expected.clone()))
    }

    fn keys(
        &self,
        session: &serde_json::Value,
        hash: &str,
        material: Option<&HostAuthSessionMaterial>,
    ) -> Result<SessionKeys> {
        match material {
            Some(material) => {
                super::host_material::legacy_authority::verified_keys(session, hash, material)
            }
            None => RuntimeLibrary::supplied_migration_keys(self.profile, session["user"].as_str()),
        }
    }
}

fn digest(bytes: impl AsRef<[u8]>) -> String {
    hex::encode(Sha256::digest(bytes))
}

#[derive(Debug)]
struct Cancelled;
impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Preview migration cancelled")
    }
}
impl std::error::Error for Cancelled {}

/// Match locked discovery to the existing journal scope; admission checks presence globally.
pub(crate) fn pending_at(root: &Path) -> Result<Option<StoreScope>> {
    let Some(area) = LocalSpaceNamespace::open_configured(root)? else {
        return Ok(None);
    };
    Ok(Journal::read(&area)?
        .filter(|j| j.phase.pending())
        .map(|j| j.scope))
}

impl LibraryLock {
    /// Call before admitting any worker, including after a process restart.
    pub fn preview_migration_pending(&self) -> Result<bool> {
        let location = Location::current(self)?;
        Ok(pending_at(&location.root)?.is_some())
    }

    /// Re-entry after an uncertain commit uses the same journal. Once all stores
    /// committed, publication and retry require no second Vault resolution.
    pub fn migrate_preview(
        &self,
        request: &PreviewMigration<'_>,
        material: Option<&HostAuthSessionMaterial>,
        cancelled: impl Fn() -> bool,
    ) -> Result<StoreScope> {
        let check = || {
            if cancelled() {
                Err(Cancelled.into())
            } else {
                Ok(())
            }
        };
        let result = self.run_preview(request, material, &check);
        if result.as_ref().is_err_and(|err| err.is::<Cancelled>())
            && self.preview_migration_pending()?
            && !RuntimeLibrary::has_local_parent(request.profile)?
        {
            self.rollback_preview_migration()?;
        }
        result
    }

    fn run_preview(
        &self,
        request: &PreviewMigration<'_>,
        material: Option<&HostAuthSessionMaterial>,
        check: &dyn Fn() -> Result<()>,
    ) -> Result<StoreScope> {
        let location = Location::current(self)?;
        let _root = location.guard_root()?;
        let _auth = login_transaction::preview_auth_guard()?;
        let (session, hash) = request.verify(&location)?;
        let owner = session["user"].as_str().unwrap_or("local");
        ensure!(!owner.trim().is_empty(), "missing legacy owner");
        let fingerprint = digest(serde_json::to_vec(request)?);
        let area = LocalSpaceNamespace::open(&location.root)?;
        let previous = Journal::read(&area)?;
        if RuntimeLibrary::has_local_parent(request.profile)? {
            let mut journal = previous.context("unrelated local generation")?;
            ensure!(
                journal.request == fingerprint
                    && matches!(journal.phase, Phase::Publishing | Phase::Complete),
                "unrelated published migration"
            );
            if journal.phase == Phase::Complete {
                let store = LocalStore::open_preview(&journal.scope.database)?;
                ensure!(
                    RuntimeLibrary::open_local_parent(self, &store)? == journal.scope,
                    "completed scope changed"
                );
                return Ok(journal.scope);
            }
            return journal.publish(self, &area, &location, &|| Ok(()));
        }
        let mut keys = None;
        let mut journal = match previous {
            Some(j) if j.phase.pending() => {
                ensure!(
                    j.request == fingerprint && j.phase != Phase::RollingBack,
                    "different migration or rollback pending"
                );
                j.recover_legacy_journals(self, &area, &location)?;
                j
            }
            other => {
                ensure!(
                    !other.is_some_and(
                        |j| j.phase == Phase::Complete && j.scope.profile == location.profile
                    ),
                    "missing published parent"
                );
                check()?;
                let unlocked = request.keys(&session, &hash, material)?;
                let legacy = RuntimeLibrary::legacy(&unlocked, owner, request.profile);
                let journal = Journal::begin(
                    self,
                    &location,
                    &area,
                    request,
                    &legacy,
                    owner,
                    hash,
                    fingerprint,
                )?;
                keys = Some(unlocked);
                journal
            }
        };
        let mut remaining = request.backup_budget;
        for raw in journal.members() {
            check()?;
            journal.verify(self, &area, &location)?;
            let path = journal.path(&area, &raw)?;
            let _child = journal.acquire(&raw, &path)?;
            if journal.stores[&raw].converted(
                &path,
                &journal.scope_for(&raw, &path),
                if raw == "parent" {
                    request.destination
                } else {
                    None
                },
            )? {
                continue;
            }
            ensure!(
                journal.phase == Phase::Converting,
                "published member reverted"
            );
            if keys.is_none() {
                let unlocked = request.keys(&session, &journal.session, material)?;
                journal.verify_claims(
                    self,
                    &area,
                    request,
                    &RuntimeLibrary::legacy(&unlocked, owner, request.profile),
                )?;
                keys = Some(unlocked);
            }
            journal.upgrade(
                &area,
                request,
                &raw,
                &path,
                keys.as_ref().context("migration keys unavailable")?,
                &mut remaining,
                check,
            )?;
        }
        journal.publish(self, &area, &location, check)
    }

    /// Complete a pending publication after all SQLite commits, without Vault input.
    pub fn finish_preview_migration(&self) -> Result<StoreScope> {
        let location = Location::current(self)?;
        let _root = location.guard_root()?;
        let _auth = login_transaction::preview_auth_guard()?;
        let area = LocalSpaceNamespace::open_configured(&location.root)?
            .context("missing installation")?;
        let mut journal = Journal::read(&area)?.context("missing migration journal")?;
        journal.publish(self, &area, &location, &|| Ok(()))
    }

    /// Only an unpublished, unchanged generation may return to its private backups.
    pub fn rollback_preview_migration(&self) -> Result<()> {
        let location = Location::current(self)?;
        let _root = location.guard_root()?;
        let _auth = login_transaction::preview_auth_guard()?;
        let Some(area) = LocalSpaceNamespace::open_configured(&location.root)? else {
            return Ok(());
        };
        let Some(mut journal) = Journal::read(&area)? else {
            return Ok(());
        };
        if journal.phase == Phase::Restored {
            return Ok(());
        }
        ensure!(
            journal.phase.pending() && !RuntimeLibrary::has_local_parent(&location.profile)?,
            "published migration cannot be rolled back"
        );
        journal.verify(self, &area, &location)?;
        let mut locked = Vec::new();
        for raw in journal.members() {
            let path = journal.path(&area, &raw)?;
            let lease = journal.acquire(&raw, &path)?;
            let scope = journal.scope_for(&raw, &path);
            if journal.stores[&raw].converted(&path, &scope, journal.destination_for(&raw))? {
                respire_core_sdk::with_index_root(path.parent(), || {
                    LocalStore::open_preview(&path).map(drop)
                })?;
                locked.push((raw, path, lease));
            }
        }
        journal.phase = Phase::RollingBack;
        journal.save(&area)?;
        for (raw, path, _lease) in locked.into_iter().rev() {
            journal.verify(self, &area, &location)?;
            ensure!(journal.path(&area, &raw)? == path, "rollback path changed");
            ensure!(
                journal.stores[&raw].converted(
                    &path,
                    &journal.scope_for(&raw, &path),
                    journal.destination_for(&raw)
                )?,
                "rollback generation changed"
            );
            journal.stores[&raw].restore(&path)?;
        }
        journal.phase = Phase::Restored;
        journal.save(&area)
    }
}
