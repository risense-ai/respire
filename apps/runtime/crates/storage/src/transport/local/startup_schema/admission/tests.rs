#![cfg(test)]

use super::super::{all_steps, startup_schema_tests::golden_db, witness};
use super::*;
use std::collections::BTreeMap;

const EMPTY: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../../test-cases/fixtures/db/respire-1x-synthetic.db"
));
const POPULATED: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../../test-cases/fixtures/db/comprehensive-synthetic.db"
));
use super::super::preview::references;

fn candidate(db: &Connection) -> Result<()> {
    let tx = db.unchecked_transaction()?;
    super::super::preview::initialize(&tx)?;
    tx.pragma_update(None, "user_version", 2)?;
    tx.commit()?;
    Ok(())
}

fn initialize(db: &Connection) -> Result<()> {
    witness::register_witness_functions(db)?;
    all_steps(db)?;
    db.pragma_update(None, "user_version", 1)?;
    Ok(())
}

fn snapshot(dir: &Path) -> Result<BTreeMap<PathBuf, Vec<u8>>> {
    let mut files = BTreeMap::new();
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        files.insert(path.clone(), fs::read(path)?);
    }
    Ok(files)
}

#[cfg(unix)]
#[test]
fn inspection_accepts_owned_staging_beneath_a_symlinked_temp_ancestor() -> Result<()> {
    let root = tempfile::tempdir()?;
    let root_path = root.path().canonicalize()?;
    let actual = root_path.join("actual-temp");
    let alias = root_path.join("temp-alias");
    fs::create_dir(&actual)?;
    std::os::unix::fs::symlink(&actual, &alias)?;
    let source = root_path.join("source.db");
    fs::write(&source, POPULATED)?;
    let staging = tempfile::tempdir_in(&alias)?;
    assert!(staging.path().starts_with(&alias));
    let staging_path = staging.path().to_owned();
    let inspected = inspect_in_staging(&source, references()?, staging)?;
    assert_eq!(inspected.route, Route::UpgradeUnversioned);
    let opened = Path::new(inspected.db.path().unwrap());
    assert_eq!(opened, opened.canonicalize()?);
    assert_eq!(fs::read(&source)?, POPULATED);
    drop(inspected);
    assert!(!staging_path.exists());
    Ok(())
}

#[cfg(unix)]
#[test]
fn inspection_still_refuses_linked_source_and_database_leaf() -> Result<()> {
    let root = tempfile::tempdir()?;
    let root_path = root.path().canonicalize()?;
    let source = root_path.join("source.db");
    fs::write(&source, POPULATED)?;
    let linked = root_path.join("linked.db");
    std::os::unix::fs::symlink(&source, &linked)?;
    assert!(inspect_existing(&linked, references()?).is_err());
    assert!(Connection::open_with_flags(
        &linked,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    ).is_err());
    assert_eq!(fs::read(&source)?, POPULATED);
    assert!(fs::symlink_metadata(&linked)?.file_type().is_symlink());
    assert!(inspect_existing(&root_path.join("missing.db"), references()?).is_err());
    assert!(!root_path.join("missing.db").exists());
    Ok(())
}

#[test]
fn inspection_does_not_fall_back_when_staging_directory_cannot_be_resolved() -> Result<()> {
    let root = tempfile::tempdir()?;
    let source = root.path().join("source.db");
    fs::write(&source, POPULATED)?;
    let staging = tempfile::tempdir_in(root.path())?;
    let removed = staging.path().to_owned();
    fs::remove_dir(&removed)?;
    assert!(inspect_in_staging(&source, references()?, staging).is_err());
    assert!(!removed.exists());
    assert_eq!(fs::read(&source)?, POPULATED);
    Ok(())
}

fn check(path: &Path, known: &References, expected: Option<Route>) -> Result<()> {
    let dir = path.parent().unwrap();
    let before = snapshot(dir)?;
    for intent in [
        Intent::Existing,
        Intent::Detached,
        Intent::Ambiguous,
        Intent::VerifiedUnused,
    ] {
        let result = classify(path, intent, known);
        if matches!(intent, Intent::Existing | Intent::Detached) && expected.is_some() {
            assert_eq!(Some(result?).as_ref(), expected.as_ref());
        } else {
            assert!(result.is_err(), "{intent:?} admitted {result:?}");
        }
        assert!(snapshot(dir)? == before, "profile changed for {intent:?}");
    }
    Ok(())
}

#[test]
fn only_verified_unused_can_reserve_an_absent_destination() -> Result<()> {
    let known = references()?;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("library.db");
    fs::write(dir.path().join("session.json"), "{}")?;
    for intent in [Intent::Existing, Intent::Detached, Intent::Ambiguous] {
        assert!(reserve_fresh(&path, intent, known).is_err());
        assert!(!path.exists());
    }
    for suffix in ["-wal", "-shm", "-journal"] {
        let evidence = sidecar(&path, suffix);
        fs::write(&evidence, "pending")?;
        check(&path, known, None)?;
        fs::remove_file(evidence)?;
    }
    drop(reserve_fresh(&path, Intent::VerifiedUnused, known)?);
    check(&path, known, None)?;
    let db = Connection::open(&path)?;
    initialize(&db)?;
    candidate(&db)?;
    drop(db);
    assert!(reserve_fresh(&path, Intent::VerifiedUnused, known).is_err());
    check(&path, known, Some(Route::Current))
}

#[test]
fn collision_requires_reclassification_without_overwrite() -> Result<()> {
    let known = references()?;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("library.db");
    assert_eq!(
        classify(&path, Intent::VerifiedUnused, known)?,
        Route::CreateExclusively
    );
    fs::write(&path, POPULATED)?;
    assert!(reserve_fresh(&path, Intent::VerifiedUnused, known).is_err());
    assert!(fs::read(&path)? == POPULATED);
    check(&path, known, Some(Route::UpgradeUnversioned))
}

#[test]
fn inspected_legacy_and_upgraded_variants() -> Result<()> {
    let known = references()?;
    for (bytes, route) in [
        (EMPTY, Route::UpgradeUnversioned),
        (POPULATED, Route::UpgradeUnversioned),
        (golden_db()?.as_slice(), Route::UpgradeHistorical),
    ] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("library.db");
        fs::write(&path, bytes)?;
        check(&path, known, Some(route))?;
        let db = Connection::open(&path)?;
        initialize(&db)?;
        drop(db);
        check(&path, known, Some(Route::UpgradeV1))?;
        candidate(&Connection::open(&path)?)?;
        check(&path, known, Some(Route::Current))?;
    }
    Ok(())
}

#[test]
fn empty_and_populated_v1_follow_committed_wal_without_repair() -> Result<()> {
    let known = references()?;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("library.db");
    let db = Connection::open(&path)?;
    initialize(&db)?;
    check(&path, known, Some(Route::UpgradeV1))?;
    db.execute_batch(
        "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;
        INSERT INTO meta(key,value) VALUES('synthetic_binding','bound');
        INSERT INTO memories(id,updated_at) VALUES('synthetic','2026-11-26');",
    )?;
    assert!(db.prepare("SELECT 1 FROM sync_outbox")?.exists([])?);
    check(&path, known, Some(Route::UpgradeV1))?;
    candidate(&db)?;
    check(&path, known, Some(Route::Current))?;
    db.execute_batch("DROP VIEW memory_entries")?;
    check(&path, known, None)
}

#[test]
fn unknown_partial_and_mislabeled_sources_are_preserved() -> Result<()> {
    let known = references()?;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("library.db");
    fs::write(dir.path().join("session.json"), "{}")?;
    fs::write(&path, "malformed")?;
    check(&path, known, None)?;
    fs::remove_file(&path)?;
    Connection::open(&path)?.execute_batch("VACUUM")?;
    check(&path, known, None)?;
    for sql in [
        "DROP INDEX idx_memories_updated",
        "DROP TRIGGER sync_capture_insert",
        "DROP TABLE meta",
        "ALTER TABLE sync_outbox RENAME COLUMN op_id TO missing",
    ] {
        fs::write(&path, EMPTY)?;
        Connection::open(&path)?.execute_batch(sql)?;
        check(&path, known, None)?;
    }
    fs::remove_file(&path)?;
    for sql in ["PRAGMA user_version=-1", "PRAGMA user_version=3", "PRAGMA user_version=2", "DELETE FROM retrieval_revision", "DROP TABLE sync_outbox", "DROP TRIGGER sync_capture_insert; CREATE TRIGGER sync_capture_insert AFTER INSERT ON memories BEGIN SELECT 1; END"] {
        initialize(&Connection::open(&path)?)?;
        Connection::open(&path)?.execute_batch(sql)?;
        check(&path, known, None)?;
        fs::remove_file(&path)?;
    }
    Ok(())
}

#[cfg(windows)]
#[test]
fn denied_read_does_not_initialize_or_repair() -> Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    let known = references()?;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("library.db");
    fs::write(&path, POPULATED)?;
    let before = snapshot(dir.path())?;
    let lock = File::options().read(true).share_mode(0).open(&path)?;
    for intent in [Intent::Existing, Intent::Detached, Intent::VerifiedUnused] {
        assert!(classify(&path, intent, known).is_err());
    }
    drop(lock);
    assert!(snapshot(dir.path())? == before);
    Ok(())
}
