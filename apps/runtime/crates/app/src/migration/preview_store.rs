//! The storage transaction verifies schema, parity and the original online backup.
//! Checkpoint a logical digest before it commits so an interrupted caller can
//! distinguish that exact conversion from a replacement or subsequent edits.
use super::*;
use crate::transport::local::{PreviewBinding, PreviewUpgrade};
use rusqlite::{types::ValueRef, Connection, OpenFlags};
use std::collections::BTreeSet;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Evidence {
    original: String,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    prepared: Option<Prepared>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Prepared {
    backup: String,
    converted: String,
    meta_end: i64,
}

pub(super) fn reader(path: &Path) -> Result<Connection> {
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    crate::transport::local::register_witness_functions(&db)?;
    Ok(db)
}

fn frame(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_le_bytes());
    hash.update(bytes);
}

// Online Backup can change file headers and journal mode. Stream typed cells in
// table b-tree order so a WAL checkpoint or restore cannot change the identity.
fn fingerprint(db: &Connection, converted: Option<i64>) -> Result<String> {
    let mut hash = Sha256::new();
    let mut tables = db
        .prepare("SELECT name FROM sqlite_schema WHERE type='table' ORDER BY name")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if converted.is_none() {
        hash.update(version(db)?.to_le_bytes());
        tables.push("sqlite_schema".into());
    }
    for name in tables {
        // This derived index is built by storage after the receipt callback.
        if converted.is_some() && name == "memory_link_index" {
            continue;
        }
        frame(&mut hash, name.as_bytes());
        let table = name.replace('"', "\"\"");
        let sql = match (name.as_str(), converted) {
            ("meta", Some(end)) => format!("SELECT * FROM meta NOT INDEXED WHERE rowid <= {end}"),
            _ => format!(r#"SELECT * FROM main."{table}" NOT INDEXED"#),
        };
        let mut statement = db.prepare(&sql)?;
        let count = statement.column_count();
        for column in statement.column_names() {
            frame(&mut hash, column.as_bytes());
        }
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            hash.update(b"row");
            for i in 0..count {
                match row.get_ref(i)? {
                    ValueRef::Null => hash.update(b"N"),
                    ValueRef::Integer(n) => {
                        hash.update(b"I");
                        hash.update(n.to_le_bytes());
                    }
                    ValueRef::Real(n) => {
                        hash.update(b"R");
                        hash.update(n.to_le_bytes());
                    }
                    ValueRef::Text(bytes) => {
                        hash.update(b"T");
                        frame(&mut hash, bytes);
                    }
                    ValueRef::Blob(bytes) => {
                        hash.update(b"B");
                        frame(&mut hash, bytes);
                    }
                }
            }
        }
    }
    Ok(hex::encode(hash.finalize()))
}

pub(super) fn version(db: &Connection) -> Result<i64> {
    Ok(db.query_row("PRAGMA user_version", [], |row| row.get(0))?)
}
pub(super) fn size(db: &Connection) -> Result<u64> {
    let pages: u64 = db.query_row("PRAGMA page_count", [], |row| row.get(0))?;
    let bytes: u64 = db.query_row("PRAGMA page_size", [], |row| row.get(0))?;
    pages.checked_mul(bytes).context("invalid database size")
}
fn backups(path: &Path) -> Result<BTreeSet<String>> {
    let prefix = format!(
        "{}.bak-pre-v2-",
        path.file_name()
            .and_then(|s| s.to_str())
            .context("invalid database leaf")?
    );
    let mut names = BTreeSet::new();
    for item in std::fs::read_dir(path.parent().context("invalid database directory")?)? {
        let item = item?;
        if let Ok(name) = item.file_name().into_string() {
            if name.starts_with(&prefix) {
                names.insert(name);
            }
        }
    }
    Ok(names)
}

impl Evidence {
    fn recover_legacy_journal(&self, path: &Path) -> Result<()> {
        let mut journal = path.as_os_str().to_owned();
        journal.push("-journal");
        let journal = PathBuf::from(journal);
        match std::fs::symlink_metadata(&journal) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            result => ensure!(result?.is_file(), "unidentified rollback journal"),
        }
        for suffix in ["-wal", "-shm"] {
            let mut sidecar = path.as_os_str().to_owned();
            sidecar.push(suffix);
            ensure!(
                !Path::new(&sidecar).try_exists()?,
                "ambiguous recovery sidecars"
            );
        }
        // SQLite interprets its own journal. Authenticate the recovered private
        // copy before allowing it to recover the selected live generation.
        let stage = tempfile::tempdir()?;
        // Resolve the owned temp directory, not the database leaf. macOS /var
        // may be an alias; SQLite NOFOLLOW still protects each opened file.
        let stage_root = stage.path().canonicalize()?;
        let copy = stage_root.join("library.db");
        std::fs::copy(path, &copy)?;
        std::fs::copy(&journal, stage_root.join("library.db-journal"))?;
        let recover = |selected: &Path| -> Result<()> {
            let mut db = Connection::open_with_flags(
                selected,
                OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
            )?;
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Exclusive)?;
            ensure!(
                fingerprint(&tx, None)? == self.original,
                "recovered legacy generation changed"
            );
            tx.commit()?;
            // A cold journal may survive SQLite's rollback. Let SQLite retire
            // it without changing data; never unlink recovery evidence ourselves.
            for mode in ["TRUNCATE", "DELETE"] {
                let actual: String =
                    db.pragma_update_and_check(None, "journal_mode", mode, |row| row.get(0))?;
                ensure!(
                    actual.eq_ignore_ascii_case(mode),
                    "rollback journal mode changed"
                );
            }
            Ok(())
        };
        recover(&copy)?;
        recover(path)
    }

    pub fn legacy(path: &Path) -> Result<(Self, u64)> {
        // Stop at storage's verified, read-only preparation boundary. All children
        // must be admissible before the first write to any member of the set.
        let mut result = None;
        let inspected = LocalStore::upgrade_preview(
            path,
            |db| {
                result = Some((
                    Self {
                        original: fingerprint(db, None)?,
                        prepared: None,
                    },
                    size(db)?,
                ));
                anyhow::bail!("inspection only")
            },
            super::super::convert_v1_memory_receipts,
        );
        if let Some(evidence) = result {
            return Ok(evidence);
        }
        inspected?;
        anyhow::bail!("unowned Preview generation")
    }
    pub(super) fn verified_backup(&self, path: &Path) -> Result<PathBuf> {
        let prepared = self.prepared.as_ref().context("missing conversion proof")?;
        ensure!(
            backups(path)?.contains(&prepared.backup),
            "missing private backup"
        );
        let backup = path.with_file_name(&prepared.backup);
        let db = reader(&backup)?;
        let check: String = db.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
        ensure!(
            check == "ok" && fingerprint(&db, None)? == self.original,
            "private backup changed"
        );
        Ok(backup)
    }
    pub fn converted(
        &self,
        path: &Path,
        scope: &StoreScope,
        destination: Option<&str>,
    ) -> Result<bool> {
        let mut db = reader(path)?;
        let tx = db.transaction()?;
        if version(&tx)? < 2 {
            ensure!(
                fingerprint(&tx, None)? == self.original,
                "legacy generation changed"
            );
            return Ok(false);
        }
        let proof = self
            .prepared
            .as_ref()
            .context("unverified converted database")?;
        ensure!(
            fingerprint(&tx, Some(proof.meta_end))? == proof.converted,
            "converted data changed"
        );
        let extra: i64 = tx.query_row(
            "SELECT count(*) FROM meta WHERE rowid>?1",
            [proof.meta_end],
            |r| r.get(0),
        )?;
        ensure!(extra <= 1, "unexpected converted metadata");
        // Only the handoff receipt can have appeared since the conversion.
        if extra == 1 {
            respire_core_sdk::with_index_root(path.parent(), || {
                let store = LocalStore::open_read_only(path)?;
                store.verified_store_owner(scope)?;
                if let Some(address) = destination {
                    ensure!(store.bound_to(scope, &scope.owner, address)?, "binding changed");
                }
                Ok(())
            })?;
        }
        self.verified_backup(path)?;
        Ok(true)
    }
    pub fn restore(&self, path: &Path) -> Result<()> {
        let backup = self.verified_backup(path)?;
        respire_core_sdk::with_index_root(path.parent(), || {
            let store = LocalStore::open_preview(path)?;
            let proof = self.prepared.as_ref().context("missing conversion proof")?;
            let result = store.rollback_preview_stage(&backup, |live, source| {
                ensure!(fingerprint(live, Some(proof.meta_end))? == proof.converted,
                    "converted generation changed before rollback");
                ensure!(fingerprint(source, None)? == self.original, "backup changed before rollback");
                Ok(())
            })?;
            ensure!(
                result.post_commit_warning.is_none(),
                "rollback requires reconciliation"
            );
            ensure!(
                fingerprint(&reader(path)?, None)? == self.original,
                "restored generation differs"
            );
            Ok(())
        })
    }
}

impl Journal {
    pub fn recover_legacy_journals(
        &self,
        lock: &LibraryLock,
        area: &LocalSpaceNamespace,
        location: &Location,
    ) -> Result<()> {
        self.verify(lock, area, location)?;
        for raw in self.members() {
            let path = self.path(area, &raw)?;
            let _lease = self.acquire(&raw, &path)?;
            self.stores[&raw].recover_legacy_journal(&path)?;
        }
        Ok(())
    }

    pub fn upgrade(
        &mut self,
        area: &LocalSpaceNamespace,
        request: &PreviewMigration<'_>,
        raw: &str,
        path: &Path,
        keys: &SessionKeys,
        budget: &mut u64,
        check: &dyn Fn() -> Result<()>,
    ) -> Result<()> {
        let before = backups(path)?;
        let original = self.stores[raw].original.clone();
        let ids: Vec<_> = request
            .uncaptured
            .get(raw)
            .into_iter()
            .flatten()
            .map(String::as_str)
            .collect();
        let binding = if raw == "parent" && request.destination.is_some() {
            PreviewBinding::Bound {
                epoch: request.epoch,
            }
        } else {
            PreviewBinding::Device
        };
        let backup = LocalStore::upgrade_preview(
            path,
            |db| {
                check()?;
                ensure!(
                    fingerprint(db, None)? == original,
                    "source changed before conversion"
                );
                let available = *budget;
                *budget = available
                    .checked_sub(size(db)?)
                    .context("migration backup budget exhausted")?;
                Ok(PreviewUpgrade {
                    keys,
                    backup_budget: available,
                    binding,
                    uncaptured: &ids,
                })
            },
            |tx, keys| {
                check()?;
                super::super::convert_v1_memory_receipts(tx, keys)?;
                let files = backups(path)?;
                let mut candidates = files.difference(&before);
                let backup = candidates
                    .next()
                    .context("backup publication missing")?
                    .clone();
                ensure!(candidates.next().is_none(), "ambiguous backup publication");
                let meta_end =
                    tx.query_row("SELECT coalesce(max(rowid),0) FROM meta", [], |r| r.get(0))?;
                let converted = fingerprint(tx, Some(meta_end))?;
                self.stores
                    .get_mut(raw)
                    .context("missing migration member")?
                    .prepared = Some(Prepared {
                    backup,
                    converted,
                    meta_end,
                });
                self.stores[raw].verified_backup(path)?;
                self.save(area)?;
                check()
            },
        )?
        .context("unverified current generation")?;
        ensure!(
            self.stores[raw].verified_backup(path)? == backup,
            "unexpected backup path"
        );
        check()
    }
}
