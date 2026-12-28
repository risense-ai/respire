//! Standalone SQLite transfer. Recovery never selects a profile or starts a worker.
use super::{startup_schema, store_scope, witness::WitnessReport};
use anyhow::{ensure, Context, Result};
use rusqlite::{Connection, OpenFlags};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[cfg(test)]
mod tests;

fn reader(path: &Path) -> Result<Connection> {
    Ok(Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?)
}

fn validate_detached(db: &Connection) -> Result<()> {
    ensure!(
        startup_schema::preview_current(db)?,
        "expected a Preview library"
    );
    ensure!(
        !db.prepare("SELECT 1 FROM meta WHERE key=?1")?
            .exists([store_scope::KEY])?,
        "portable image contains a store handoff"
    );
    ensure!(
        !db.prepare("SELECT 1 FROM access_grants")?.exists([])?,
        "portable image contains grants"
    );
    ensure!(
        !db.prepare("PRAGMA foreign_key_check")?.exists([])?,
        "portable foreign key violation"
    );
    ensure!(
        WitnessReport::verify(db)?.intact,
        "portable witness mismatch"
    );
    Ok(())
}

fn check_standalone(db: &Connection) -> Result<()> {
    let mode: String = db.query_row("PRAGMA journal_mode", [], |r| r.get(0))?;
    ensure!(
        mode.eq_ignore_ascii_case("delete"),
        "backup requires a sidecar"
    );
    let check: String = db.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
    ensure!(check == "ok", "portable SQLite integrity failure");
    Ok(())
}

/// A stale journal at an unused name could change the published generation on open.
fn check_sidecars(path: &Path) -> Result<()> {
    for suffix in ["-journal", "-wal", "-shm"] {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        match fs::symlink_metadata(name) {
            Ok(_) => anyhow::bail!("unexpected SQLite sidecar"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

/// Online Backup reads the committed WAL into a SQLite-owned temporary file.
/// Only the compacted, redacted image crosses into the destination directory.
pub fn export_portable(source: &Path, destination: &Path) -> Result<()> {
    ensure!(
        !destination.try_exists()?,
        "backup destination already exists"
    );
    check_sidecars(destination)?;
    let db = reader(source)?;
    let snapshot = db.unchecked_transaction()?;
    snapshot
        .prepare("SELECT id FROM memories LIMIT 1")?
        .exists([])?;
    let mut backup = Connection::open("")?;
    super::migration_backup::copy_and_check(&snapshot, &mut backup)?;
    snapshot.commit()?;
    drop(db);
    let preview = startup_schema::preview_current(&backup)?;
    if preview {
        backup.execute_batch("PRAGMA secure_delete=ON")?;
        backup.execute("DELETE FROM meta WHERE key=?1", [store_scope::KEY])?;
    } else {
        ensure!(
            !backup
                .prepare("SELECT 1 FROM pragma_table_info('memories') WHERE name='payload_user'")?
                .exists([])?,
            "unversioned structured library requires recovery"
        );
    }
    remove_grants(&mut backup)?;
    let parent = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .canonicalize()?;
    // Resolve the staging directory before tempfile records its path. Keep
    // the destination leaf and exclusive publication checks unchanged.
    let output = tempfile::NamedTempFile::new_in(&parent)?;
    backup.execute(
        "VACUUM INTO ?1",
        [output.path().to_str().context("invalid backup path")?],
    )?;
    drop(backup);
    let copy = reader(output.path())?;
    check_standalone(&copy)?;
    if preview {
        validate_detached(&copy)?;
    }
    drop(copy);
    output.as_file().sync_all()?;
    check_sidecars(destination)?;
    output.persist_noclobber(destination)?;
    Ok(())
}

/// Restore an inert generation beneath a caller-owned private root. Pending
/// evidence stays detached. A device handoff requires separate reconciliation.
pub fn restore_portable_offline(source: &Path, profile: &Path) -> Result<PathBuf> {
    check_sidecars(source)?;
    let inspected = fs::symlink_metadata(source)?;
    let mut input = restore_source(source, &inspected)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(profile)?;
    }
    #[cfg(not(unix))]
    fs::create_dir(profile)?;
    let path = profile.join("detached.db");
    let result = (|| -> Result<()> {
        let stage_parent = profile.canonicalize()?;
        let mut output = tempfile::NamedTempFile::new_in(&stage_parent)?;
        let size = input.metadata()?.len();
        ensure!(
            size > 0 && std::io::copy(&mut input, &mut output)? == size,
            "incomplete backup file"
        );
        check_sidecars(source)?;
        output.as_file().sync_all()?;
        let copy = reader(output.path())?;
        check_standalone(&copy)?;
        validate_detached(&copy)?;
        drop(copy);
        output.persist_noclobber(&path)?;
        Ok(())
    })();
    if let Err(error) = result {
        fs::remove_dir(profile).context("failed to remove incomplete offline profile")?;
        return Err(error);
    }
    Ok(path)
}

fn restore_source(source: &Path, inspected: &fs::Metadata) -> Result<fs::File> {
    ensure!(inspected.is_file(), "expected a regular backup file");
    let mut options = fs::File::options();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let input = options.open(source)?;
    let opened = input.metadata()?;
    ensure!(opened.is_file(), "expected a regular backup file");
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        ensure!(
            opened.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
            "backup source became a reparse point"
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(
            (opened.dev(), opened.ino()) == (inspected.dev(), inspected.ino()),
            "backup source changed while opening"
        );
    }
    Ok(input)
}

// This accepts only the detached, exclusively-created backup, not the
// serving library. A rollback image deliberately takes the other policy lane.
pub fn sanitize_detached_backup(backup: &mut Connection) -> Result<()> {
    if remove_grants(backup)? {
        // Rebuild to remove grant bytes in freelist pages of an archive.
        backup.execute_batch("VACUUM")?;
    }
    Ok(())
}

fn remove_grants(backup: &mut Connection) -> Result<bool> {
    let has_grants = backup
        .prepare("SELECT 1 FROM sqlite_master WHERE type='table' AND name='access_grants'")?
        .exists([])?;
    if has_grants {
        backup.execute_batch("PRAGMA secure_delete=ON;")?;
        let transaction = backup.transaction()?;
        let before = transaction.total_changes();
        let removed = transaction.execute("DELETE FROM access_grants", [])? as u64;
        ensure!(
            transaction.total_changes() - before == removed,
            "snapshot grant removal changed unrelated rows"
        );
        transaction.commit()?;
        ensure!(
            !backup
                .prepare("SELECT 1 FROM access_grants LIMIT 1")?
                .exists([])?,
            "snapshot still contains access grants"
        );
    }
    Ok(has_grants)
}
