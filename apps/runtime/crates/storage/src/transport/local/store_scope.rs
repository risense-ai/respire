//! Preview handoff evidence. The migration owner supplies the verified selection
//! independently of this database. A missing receipt never admits a worker.
use super::{structured_record, LocalStore};
use anyhow::{ensure, Context, Result};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, path::PathBuf};

#[cfg(test)]
#[path = "store_scope_tests.rs"]
mod tests;

pub(super) const KEY: &str = "preview.store.scope.v1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoreScope {
    pub installation: PathBuf,
    pub profile: PathBuf,
    pub database: PathBuf,
    pub generation: String,
    pub space: String,
    pub owner: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Destination {
    account: String,
    address: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    scope: StoreScope,
    library: String,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    destination: Option<Destination>,
}

impl Receipt {
    fn bound_to(&self, account: &str, destination: &str) -> Result<bool> {
        ensure!(!account.trim().is_empty() && !destination.trim().is_empty(), "missing sync destination");
        let Some(current) = &self.destination else {
            return Ok(false);
        };
        ensure!(current.address == destination && current.account == account, "sync destination changed");
        Ok(true)
    }
}

impl LocalStore {
    fn library_id(&self) -> Result<String> {
        Ok(self.connection.query_row(
            "SELECT value FROM meta WHERE key='witness_library_id_v1'",
            [],
            |r| r.get(0),
        )?)
    }

    fn receipt(&self) -> Result<Option<Receipt>> {
        let raw: Option<String> = self
            .connection
            .prepare_cached("SELECT value FROM meta WHERE key=?1")?
            .query_row([KEY], |r| r.get(0))
            .optional()?;
        let Some(raw) = raw else { return Ok(None) };
        let receipt: Receipt = serde_json::from_str(&raw)?;
        ensure!(
            receipt.library == self.library_id()?
                && !receipt.library.is_empty()
                && receipt
                    .destination
                    .as_ref()
                    .is_none_or(|s| !s.address.trim().is_empty() && !s.account.trim().is_empty()),
            "invalid store receipt"
        );
        Ok(Some(receipt))
    }

    fn selected(&self, scope: &StoreScope) -> Result<Receipt> {
        self.selected_at(scope, &scope.database)
    }

    fn selected_at(&self, scope: &StoreScope, current: &std::path::Path) -> Result<Receipt> {
        let receipt = self.receipt()?.context("store handoff required")?;
        ensure!(
            &receipt.scope == scope
                && self
                    .database_path()
                    .context("missing database")?
                    .canonicalize()?
                    == current,
            "store selection changed"
        );
        Ok(receipt)
    }

    /// Called only by verified handoff, before publishing the selection. Existing
    /// cloud queues retain their destination. Device history is never promoted.
    pub fn install_store_scope(&self, scope: &StoreScope, destination: Option<&str>) -> Result<()> {
        self.install_store_scope_at(scope, destination, &scope.database)
    }

    /// Bind the final native destination while its unpublished stage is still
    /// owned by the publication callback. Ordinary handoff remains path-exact.
    pub fn install_staged_store_scope(&self, scope: &StoreScope,
        staged: &respire_spawn::owner_credential::FreshLocalSpace) -> Result<()> {
        ensure!(scope.database == staged.publication_path()?.join("onememory.db"),
            "staged store destination changed");
        let current = staged.path().join("onememory.db").canonicalize()?;
        self.install_store_scope_at(scope, None, &current)
    }

    fn install_store_scope_at(&self, scope: &StoreScope, destination: Option<&str>,
        current: &std::path::Path) -> Result<()> {
        let install = || {
            ensure!(
                scope.installation.is_absolute()
                    && scope.profile.is_absolute()
                    && self
                        .database_path()
                        .context("missing database")?
                        .canonicalize()?
                        == current
                    && !scope.generation.trim().is_empty()
                    && !scope.space.trim().is_empty()
                    && !scope.owner.trim().is_empty()
                    && destination.is_none_or(|s| !s.trim().is_empty()),
                "incomplete store handoff"
            );
            if self.receipt()?.is_some() {
                ensure!(
                    self.selected_at(scope, current)?.destination.as_ref().map(|d| (d.account.as_str(), d.address.as_str())) == destination.map(|address| (scope.owner.as_str(), address)),
                    "binding changed"
                );
                return Ok(());
            }
            self.connection
                .prepare("SELECT m.content, m.payload_user, o.local_payload
                          FROM memories m CROSS JOIN sync_outbox o LIMIT 0")?;
            if destination.is_none() {
                self.require_device_queue()?;
            }
            let receipt = Receipt {
                scope: scope.clone(),
                library: self.library_id()?,
                destination: destination.map(|address| Destination { account: scope.owner.clone(), address: address.into() }),
            };
            self.connection.execute(
                "INSERT INTO meta(key,value) VALUES(?1,?2)",
                params![KEY, serde_json::to_string(&receipt)?],
            )?;
            Ok(())
        };
        if self.connection.is_autocommit() {
            self.write_transaction(install)
        } else {
            install()
        }
    }

    fn require_device_queue(&self) -> Result<()> {
        ensure!(
            !self
                .connection
                .prepare("SELECT 1 FROM sync_outbox WHERE state IN ('pending','unsealed') LIMIT 1")?
                .exists([])?,
            "unbound store contains deliverable work"
        );
        Ok(())
    }

    fn has_capture(&self) -> Result<bool> {
        Ok(self
            .connection
            .prepare_cached(
                "SELECT 1 FROM pragma_table_info('sync_outbox') WHERE name='local_payload'",
            )?
            .exists([])?)
    }

    pub(super) fn capture_required(&self) -> Result<bool> {
        match self.receipt()? {
            Some(receipt) => Ok(receipt.destination.is_some()),
            None => {
                ensure!(!self.has_capture()?, "missing store handoff");
                Ok(false)
            }
        }
    }

    /// Used after the dispatcher admits the selected database.
    pub fn local_owner(&self) -> Result<String> {
        let receipt = self.receipt()?.context("store handoff required")?;
        ensure!(self.database_path().context("missing database")?.canonicalize()? == receipt.scope.database,
            "store selection changed");
        Ok(receipt.scope.owner)
    }

    pub fn verified_store_owner(&self, scope: &StoreScope) -> Result<String> {
        Ok(self.selected(scope)?.scope.owner)
    }

    pub fn sync_destination(&self, scope: &StoreScope) -> Result<Option<(String, String)>> {
        Ok(self.selected(scope)?.destination.map(|d| (d.account, d.address)))
    }

    pub fn bound_to(&self, scope: &StoreScope, account: &str, destination: &str) -> Result<bool> {
        self.selected(scope)?.bound_to(account, destination)
    }

    /// Complete an authenticated initial head pull. A collision holds the entire
    /// binding for reconciliation. Edits committed during pull are included here,
    /// subsequent edits see the destination in their own writer transaction.
    pub fn bind_after_pull(
        &self,
        scope: &StoreScope,
        account: &str,
        destination: &str,
        remote_ids: &HashSet<String>,
    ) -> Result<usize> {
        self.write_transaction(|| {
            let mut receipt = self.selected(scope)?;
            if receipt.bound_to(account, destination)? {
                return Ok(0);
            }
            self.require_device_queue()?;
            let mut query = self.connection.prepare(&format!(
                "SELECT {} FROM memories ORDER BY id",
                structured_record::FIELDS
            ))?;
            let mut rows = query.query([])?;
            let mut count = 0;
            while let Some(row) = rows.next()? {
                let id = row.get_ref("id")?.as_str()?;
                ensure!(
                    !id.trim().is_empty() && !remote_ids.contains(id),
                    "initial pull requires collision resolution"
                );
                let Some(record) = structured_record::decode(row)? else {
                    continue;
                };
                self.capture_head(&record, true)?;
                count += 1;
            }
            drop(rows);
            ensure!(
                self.connection
                    .execute("UPDATE memories SET dirty=1 WHERE content IS NOT NULL", [])?
                    == count,
                "binding head count changed"
            );
            receipt.destination = Some(Destination { account: account.into(), address: destination.into() });
            ensure!(
                self.connection.execute(
                    "UPDATE meta SET value=?2 WHERE key=?1",
                    params![KEY, serde_json::to_string(&receipt)?]
                )? == 1,
                "missing binding receipt"
            );
            Ok(count)
        })
    }
}
