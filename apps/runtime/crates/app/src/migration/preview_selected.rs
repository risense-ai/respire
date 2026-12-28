//! Derive migration inputs inside the owner dispatcher. No client-provided paths,
//! delivery flags, catalog entries or credentials cross this boundary.
use super::*;
use rusqlite::OptionalExtension;

#[cfg(windows)]
fn available(dir: &Path) -> Result<u64> {
    let mut bytes = 0;
    winsafe::GetDiskFreeSpaceEx(
        Some(dir.to_str().context("invalid volume path")?),
        Some(&mut bytes),
        None,
        None,
    )?;
    Ok(bytes)
}
#[cfg(unix)]
fn available(dir: &Path) -> Result<u64> {
    let stat = rustix::fs::statvfs(dir)?;
    stat.f_bavail
        .checked_mul(stat.f_frsize)
        .context("free space overflow")
}

struct Inventory {
    free: u64,
    reserve: u64,
    uncaptured: BTreeMap<String, Vec<String>>,
}
impl Inventory {
    fn inspect(&mut self, raw: &str, path: &Path, committed: bool) -> Result<Option<String>> {
        ensure!(path.canonicalize()? == path, "migration source moved");
        self.free = self.free.min(available(
            path.parent().context("missing store directory")?,
        )?);
        let db = store::reader(path)?;
        let version = store::version(&db)?;
        if !committed && version < 2 {
            // Provisional reserve for structured pages, WAL and index scratch.
            let bytes = store::size(&db)?
                .checked_mul(3)
                .context("conversion size overflow")?;
            self.reserve = self
                .reserve
                .checked_add(bytes)
                .context("migration size overflow")?;
        }
        // Only the pre-outbox historical shape proves absence of prior capture.
        // Storage independently admits that exact shape before any write.
        if version == 0
            && !db
                .prepare("SELECT 1 FROM sqlite_schema WHERE name='sync_outbox'")?
                .exists([])?
        {
            let mut rows = db.prepare("SELECT id FROM memories WHERE dirty=1 ORDER BY id")?;
            let ids = rows
                .query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<Vec<String>>>()?;
            if !ids.is_empty() {
                self.uncaptured.insert(raw.into(), ids);
            }
        }
        let epoch: Option<String> = db
            .query_row(
                "SELECT value FROM meta WHERE key='sync_v2_epoch'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        ensure!(
            raw == "parent" || epoch.is_none(),
            "device space has a sync epoch"
        );
        Ok(epoch)
    }
}
impl LibraryLock {
    /// Caller holds the selected profile lease, has obtained consent and paused workers.
    pub fn migrate_selected_preview(&self, cancelled: impl Fn() -> bool) -> Result<StoreScope> {
        let location = Location::current(self)?;
        let database = service::database_path(&location.profile)?;
        ensure!(database.canonicalize()? == database, "legacy parent moved");
        if let Some(area) = LocalSpaceNamespace::open_configured(&location.root)? {
            if let Some(journal) = Journal::read(&area)?.filter(|j| j.phase.pending()) {
                let _root = location.guard_root()?;
                let _auth = login_transaction::preview_auth_guard()?;
                journal.recover_legacy_journals(self, &area, &location)?;
            }
        }
        if store::version(&store::reader(&database)?)? == 2 {
            if self.preview_migration_pending()? {
                if cancelled() && !RuntimeLibrary::has_local_parent(&location.profile)? {
                    self.rollback_preview_migration()?;
                    return Err(Cancelled.into());
                }
                return self.finish_preview_migration();
            }
            return RuntimeLibrary::open_local_parent(self, &LocalStore::open_preview(&database)?);
        }
        let (identity, aliases, selected, destination, epoch, inventory) = {
            let _root = location.guard_root()?;
            let _auth = login_transaction::preview_auth_guard()?;
            let bytes = std::fs::read(location.profile.join("session.json"))?;
            let identity =
                login_transaction::preview_identity(&location.root, &location.profile, &bytes)?;
            let session: serde_json::Value = serde_json::from_slice(&bytes)?;
            let user = session["user"].as_str();
            let keys = RuntimeLibrary::supplied_migration_keys(&location.profile, user)?;
            let lib = RuntimeLibrary::legacy(&keys, user.unwrap_or("local"), &location.profile);
            let aliases: BTreeMap<_, _> = lib
                .list_device_spaces(self)?
                .into_iter()
                .map(|s| s.into_legacy_alias())
                .collect();
            let selected = lib.active_device_space(self)?;
            let destination = session["addr"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let mut inventory = Inventory {
                free: available(&location.root)?,
                reserve: 524_288,
                uncaptured: BTreeMap::new(),
            };
            let epoch = inventory.inspect("parent", &database, false)?;
            if !aliases.is_empty() {
                let area = LocalSpaceNamespace::open_existing(&location.root)?
                    .context("missing legacy catalog")?;
                let installation = area
                    .existing_installation()?
                    .context("missing installation")?;
                let pending = Journal::read(&area)?.filter(|j| j.phase.pending());
                if let Some(journal) = &pending {
                    journal.verify(self, &area, &location)?;
                }
                let (_, claims) =
                    lib.migration_claims(self, &area, installation, &aliases, selected.as_deref())?;
                for (raw, hash) in claims {
                    let leaf = raw.strip_prefix("local-").context("invalid device ID")?;
                    area.with_library_receipt(
                        leaf,
                        |bytes| digest(bytes) == hash,
                        |dir| {
                            let _child = LibraryLock::try_acquire_device_space(dir)?;
                            let path = dir.join("onememory.db");
                            if store::version(&store::reader(&path)?)? == 2 {
                                // Reconstruct pre-outbox evidence from the original generation.
                                let source = pending
                                    .as_ref()
                                    .and_then(|j| j.stores.get(&raw))
                                    .context("unexpected structured child")?
                                    .verified_backup(&path)?;
                                inventory.inspect(&raw, &source, true)
                            } else {
                                inventory.inspect(&raw, &path, false)
                            }
                        },
                    )?
                    .context("device claim changed")??;
                }
            }
            (identity, aliases, selected, destination, epoch, inventory)
        };
        let request = PreviewMigration {
            installation: &location.root,
            profile: &location.profile,
            identity: &identity,
            aliases: &aliases,
            selected: selected.as_deref(),
            destination: destination.as_deref(),
            epoch: epoch.as_deref(),
            uncaptured: &inventory.uncaptured,
            backup_budget: inventory.free.saturating_sub(inventory.reserve),
        };
        self.migrate_preview(&request, None, cancelled)
    }
}
