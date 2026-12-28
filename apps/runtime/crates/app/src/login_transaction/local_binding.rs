//! Preview only. The dispatcher supplies the current selection under its existing
//! identity fence at each local boundary. Only detached work crosses network I/O.
use super::{auth_journal_lock_with_wait, digest, load_journal_metadata};
use crate::transport::{
    remote::{RemoteConfig, RemoteTransport},
    MemoryTransport,
};
use crate::{
    auth,
    lock::LibraryLock,
    service,
    transport::local::{LocalStore, StoreScope},
};
use anyhow::{ensure, Context, Result};
use respire_protocol::runtime::RuntimeRequestScope;
use std::{collections::HashSet, time::Duration};
use uuid::Uuid;

#[cfg(test)]
#[path = "local_binding_tests.rs"]
mod tests;

/// Borrow the live publication, never an operation's cached request scope.
pub struct Selection<'a> {
    pub ownership: &'a LibraryLock,
    pub store: &'a LocalStore,
    pub selected: &'a StoreScope,
    pub published: &'a RuntimeRequestScope,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Worker {
    scope: StoreScope,
    publication: RuntimeRequestScope,
    epoch: Uuid,
    account: String,
    destination: String,
}

pub struct InitialPull(Worker, RemoteConfig);
pub struct PulledHeads(Worker, HashSet<String>);

/// Cloud authority ended; the local library and its operation receipts remain valid.
#[derive(Debug)]
pub struct ScopeChanged;

impl std::fmt::Display for ScopeChanged {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("selected sync authority changed")
    }
}

impl std::error::Error for ScopeChanged {}

/// The existing CLI and background workers own a separate connection. Verify
/// its binding under the same selection fence at every storage and send boundary.
pub struct BoundSync<'a> {
    pub store: &'a LocalStore,
    pub keys: crate::SessionKeys,
    pub remote: RemoteTransport,
    scope: StoreScope,
    epoch: Uuid,
}

impl<'a> BoundSync<'a> {
    pub fn open(store: &'a LocalStore) -> Result<Self> {
        Self::checked(store, |scope, epoch, config| {
            let keys = auth::sync_keys(&scope.profile, epoch)?;
            Ok(Self { store, scope, epoch, keys, remote: RemoteTransport::scoped(config) })
        })
    }

    fn checked<T>(store: &LocalStore, action: impl FnOnce(StoreScope, Uuid, RemoteConfig) -> Result<T>) -> Result<T> {
        let (_journal, profile) = active_profile()?;
        store.ensure_snapshot_sync_allowed()?;
        let scope = auth::sync_parent(&profile)?;
        let (epoch, account, config) = auth::sync_session(&profile)?;
        ensure!(store.bound_to(&scope, &account, &config.address)?, "explicit binding required");
        action(scope, epoch, config)
    }

    pub fn local<T>(&self, action: impl FnOnce() -> Result<T>) -> Result<T> {
        Self::checked(self.store, |scope, epoch, _| {
            ensure!(scope == self.scope && epoch == self.epoch, "sync selection changed");
            action()
        })
    }

    pub fn expire(&self) -> Result<()> {
        self.local(|| auth::clear_selected_session(Some(self.epoch)))
    }
}

fn active_profile() -> Result<(std::fs::File, std::path::PathBuf)> {
    let journal = auth_journal_lock_with_wait(Duration::ZERO)?;
    ensure!(load_journal_metadata()?.active.is_none(), "login recovery pending");
    service::validate_client_config()?;
    service::ensure_runtime_profile()?;
    let profile = service::data_dir().canonicalize()?;
    crate::snapshot::ensure_no_incomplete_restore(&profile)?;
    Ok((journal, profile))
}

impl Selection<'_> {
    fn checked<T>(
        &self,
        action: impl FnOnce(Worker, bool, RemoteConfig) -> Result<T>,
    ) -> Result<T> {
        let (_journal, profile) = active_profile()?;
        ensure!(
            self.ownership.protects(&profile)?
                && profile == self.selected.profile
                && service::main_data_dir().canonicalize()? == self.selected.installation,
            "profile selection changed"
        );
        let owner = self.store.verified_store_owner(self.selected)?;
        self.store.ensure_snapshot_sync_allowed()?;
        ensure!(
            self.published.account_id == digest(owner.as_bytes())
                && !Uuid::parse_str(&self.published.instance_id)?.is_nil(),
            "published owner changed"
        );
        let (epoch, account, config) = auth::sync_session(&profile).context(ScopeChanged)?;
        ensure!(owner == account || (owner == "local" && self.selected.space == "parent"),
            ScopeChanged);
        let bound = self.store.bound_to(self.selected, &account, &config.address)?;
        action(
            Worker {
                scope: self.selected.clone(),
                publication: self.published.clone(),
                epoch,
                account,
                destination: config.address.clone(),
            },
            bound,
            config,
        )
    }

    /// Only an explicit bind request calls this. Repeating it after commit is a no-op.
    pub fn begin_binding(&self, account_id: &str) -> Result<Option<InitialPull>> {
        self.checked(|worker, bound, config| {
            ensure!(digest(worker.account.as_bytes()) == account_id, "binding account changed");
            Ok((!bound).then_some(InitialPull(worker, config)))
        })
    }

    pub fn admit_worker(&self) -> Result<Worker> {
        self.checked(|worker, bound, _| {
            ensure!(bound, "explicit binding required");
            Ok(worker)
        })
    }
}

impl InitialPull {
    pub fn worker(&self) -> Worker {
        self.0.clone()
    }

    /// Fetch routing identities only. Normal sync still owns the content and
    /// cursor transaction. No partial snapshot can authorize first capture.
    pub fn pull(self, before_send: impl Fn() -> Result<()>) -> Result<PulledHeads> {
        let remote = RemoteTransport::scoped(self.1);
        let mut ids = HashSet::new();
        before_send()?;
        if let Some(cap) = remote.capabilities()? {
            ensure!(
                cap.protocols.contains(&2) && !cap.epoch.is_empty(),
                "invalid sync capabilities"
            );
            let mut after = 0;
            let mut until = None;
            loop {
                before_send()?;
                let page = remote.pull_v2(&cap.epoch, after, until, true)?;
                ensure!(
                    page.epoch == cap.epoch
                        && until.is_none_or(|high| high == page.until)
                        && page.cursor >= after
                        && page.cursor <= page.until
                        && (!page.has_more || page.cursor > after),
                    "invalid initial snapshot"
                );
                for change in page.changes {
                    ensure!(
                        change.rev > after && change.rev <= page.cursor,
                        "invalid initial ordering"
                    );
                    after = change.rev;
                    ensure!(ids.insert(change.blob.id), "duplicate snapshot head");
                }
                if !page.has_more {
                    ensure!(
                        ids.len() as u64 == page.total,
                        "incomplete initial snapshot"
                    );
                    break;
                }
                after = page.cursor;
                until = Some(page.until);
            }
        } else {
            before_send()?;
            let reply = remote.fetch_rev(None)?;
            for blob in reply.blobs {
                ensure!(ids.insert(blob.id), "duplicate remote head");
            }
            ensure!(
                reply.total == 0 || ids.len() as u64 == reply.total,
                "incomplete initial pull"
            );
        }
        ensure!(
            ids.iter().all(|id| !id.trim().is_empty()),
            "invalid remote identity"
        );
        Ok(PulledHeads(self.0, ids))
    }
}

impl PulledHeads {
    pub fn publish(self, current: &Selection<'_>) -> Result<usize> {
        current.checked(|live, _, _| {
            ensure!(live == self.0, ScopeChanged);
            service::ensure_writable()?;
            current
                .store
                .bind_after_pull(&live.scope, &live.account, &live.destination, &self.1)
        })
    }
}

impl Worker {
    pub fn validate_binding(&self, current: &Selection<'_>) -> Result<()> {
        current.checked(|live, bound, _| {
            ensure!(!bound && live == *self, ScopeChanged);
            service::ensure_writable()
        })
    }

    pub fn sync_local<T>(&self, current: &Selection<'_>,
        action: impl FnOnce(crate::sync::SyncLocal<'_>) -> Result<T>) -> Result<T> {
        self.apply(current, |store| {
            let keys = auth::sync_keys(&self.scope.profile, self.epoch).context(ScopeChanged)?;
            action(crate::sync::SyncLocal::new(store, &keys))
        })
    }

    /// Revalidate before handing a sealed request to transport. The caller
    /// releases the publication fence before waiting for a reply.
    pub fn validate_send(&self, current: &Selection<'_>) -> Result<()> {
        current.checked(|live, bound, _| {
            ensure!(bound && live == *self, ScopeChanged);
            service::ensure_writable()
        })
    }

    pub fn before_send(&self, current: &Selection<'_>) -> Result<RemoteTransport> {
        current.checked(|live, bound, config| {
            ensure!(bound && live == *self, ScopeChanged);
            Ok(RemoteTransport::scoped(config))
        })
    }

    /// The existing receipt transaction executes inside the same publication
    /// fence and login journal exclusion as the final authorization check.
    pub fn apply<T>(
        &self,
        current: &Selection<'_>,
        commit: impl FnOnce(&LocalStore) -> Result<T>,
    ) -> Result<T> {
        current.checked(|live, bound, _| {
            ensure!(bound && live == *self, ScopeChanged);
            service::ensure_writable()?;
            commit(current.store)
        })
    }

    pub fn expired(&self, current: &Selection<'_>) -> Result<()> {
        current.checked(|live, _, _| {
            ensure!(live == *self, ScopeChanged);
            auth::clear_selected_session(Some(self.epoch))
        })
    }
}
