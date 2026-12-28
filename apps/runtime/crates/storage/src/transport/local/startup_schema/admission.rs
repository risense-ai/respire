use super::{schema, schema_version, Connection, OpenFlags, Path, Result};
use anyhow::{bail, ensure};
use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::PathBuf;

#[cfg(test)]
mod tests;

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq)]
enum Intent {
    VerifiedUnused,
    Existing,
    Detached,
    Ambiguous,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Route {
    #[cfg(test)]
    CreateExclusively,
    UpgradeHistorical,
    UpgradeUnversioned,
    UpgradeV1,
    Current,
}

// Pin complete DDL variants independently of the inspected source.
type Definitions = Vec<(String, String, String)>;
#[derive(Clone, Default)]
pub(super) struct References {
    pub(super) required_meta: Vec<String>,
    pub(super) historical: Definitions,
    pub(super) legacy: Vec<Definitions>,
    pub(super) current: Vec<Definitions>,
}

pub(super) fn definitions(db: &Connection) -> Result<Definitions> {
    let mut query = db.prepare(
        "SELECT type,name,replace(sql,char(13)||char(10),char(10)) FROM sqlite_schema WHERE name NOT GLOB 'sqlite_*' ORDER BY type,name",
    )?;
    let rows = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn regular_file(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            ensure!(metadata.is_file(), "unidentified database path");
            Ok(true)
        }
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

#[cfg(test)]
fn classify(path: &Path, intent: Intent, known: &References) -> Result<Route> {
    ensure!(intent != Intent::Ambiguous, "unverified library identity");
    if intent == Intent::VerifiedUnused {
        check_path(path, true)?;
        return Ok(Route::CreateExclusively);
    }
    Ok(inspect_existing(path, known)?.route)
}

// SQLite can create WAL sidecars even in read-only mode. Inspect a quiescent
// generation under the scope lease, then verify it again on the live writer.
// Drop the connection before removing its temporary directory on Windows.
pub(super) struct Inspection {
    pub(super) db: Connection,
    pub(super) route: Route,
    _staging: tempfile::TempDir,
}

pub(super) fn inspect_existing(path: &Path, known: &References) -> Result<Inspection> {
    inspect_in_staging(path, known, tempfile::tempdir()?)
}

fn inspect_in_staging(
    path: &Path,
    known: &References,
    staging: tempfile::TempDir,
) -> Result<Inspection> {
    check_path(path, false)?;
    let wal = sidecar(path, "-wal");
    let has_wal = regular_file(&wal)?;
    // macOS temp roots can include /var -> /private/var. Resolve only our
    // owned directory; NOFOLLOW must still reject a linked database leaf.
    let copy = staging.path().canonicalize()?.join("library.db");
    ensure!(fs::copy(path, &copy)? > 0, "empty library");
    if has_wal {
        fs::copy(wal, sidecar(&copy, "-wal"))?;
    }
    let db = Connection::open_with_flags(
        copy,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    let route = inspect(&db, known)?;
    Ok(Inspection {
        db,
        route,
        _staging: staging,
    })
}

pub(super) fn inspect(db: &Connection, known: &References) -> Result<Route> {
    let route = classify_schema(db, known)?;
    let check: String = db.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
    ensure!(check == "ok", "library integrity failure");
    Ok(route)
}

pub(super) fn classify_schema(db: &Connection, known: &References) -> Result<Route> {
    let version = schema_version::supported_through(db, schema_version::PREVIEW)?;
    schema::validate_existing_memory_schema(db)?;
    let actual = definitions(db)?;
    ensure!(!actual.is_empty(), "unidentified SQLite file");
    let route = match version {
        0 if known.historical == actual => Route::UpgradeHistorical,
        0 if known.legacy.contains(&actual) => Route::UpgradeUnversioned,
        1 if known.legacy.contains(&actual) => Route::UpgradeV1,
        schema_version::PREVIEW if known.current.contains(&actual) => Route::Current,
        _ => bail!("inconsistent library shape requires recovery"),
    };
    if route != Route::UpgradeHistorical {
        check_startup_rows(db, known)?;
    }
    Ok(route)
}

// Exact DDL already checks columns, triggers and indexes. Probe the required
// rows by key instead of collecting every receipt key from meta on reopen.
pub(super) fn check_startup_rows(db: &Connection, known: &References) -> Result<()> {
    let mut key = db.prepare("SELECT 1 FROM meta WHERE key=?1")?;
    for name in &known.required_meta {
        ensure!(key.exists([name])?, "missing startup metadata");
    }
    ensure!(
        db.prepare("SELECT 1 FROM retrieval_revision WHERE singleton=1")?
            .exists([])?,
        "missing retrieval revision"
    );
    Ok(())
}

#[cfg(test)]
fn reserve_fresh(path: &Path, intent: Intent, known: &References) -> Result<File> {
    ensure!(
        classify(path, intent, known)? == Route::CreateExclusively,
        "existing library"
    );
    // A collision invalidates the identity evidence. The owner must reclassify
    // with fresh evidence before trying again.
    reserve_unused(path)
}

fn check_path(path: &Path, fresh: bool) -> Result<()> {
    ensure!(
        !regular_file(&sidecar(path, "-journal"))?,
        "pending recovery"
    );
    let wal = regular_file(&sidecar(path, "-wal"))?;
    let shm = regular_file(&sidecar(path, "-shm"))?;
    if regular_file(path)? {
        ensure!(!fresh, "creation collision requires identity review");
        ensure!(!shm || wal, "orphaned shared memory");
        return Ok(());
    }
    ensure!(
        fresh && !wal && !shm,
        "missing library or evidence of prior use"
    );
    Ok(())
}

pub(super) fn reserve_unused(path: &Path) -> Result<File> {
    check_path(path, true)?;
    Ok(File::create_new(path)?)
}
