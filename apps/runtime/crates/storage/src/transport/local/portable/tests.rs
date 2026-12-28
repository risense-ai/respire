#![cfg(unix)]

use super::super::LocalStore;
use super::*;

fn fixture() -> Result<(tempfile::TempDir, PathBuf, PathBuf)> {
    let root = tempfile::tempdir()?;
    let actual = root.path().canonicalize()?.join("owned");
    let alias = root.path().canonicalize()?.join("alias");
    fs::create_dir(&actual)?;
    std::os::unix::fs::symlink(&actual, &alias)?;
    let source = actual.join("source.db");
    let store = LocalStore::create_preview(&source)?;
    store.connection.execute(
        "INSERT INTO meta(key,value) VALUES ('synthetic-portable','retained-value')",
        [],
    )?;
    drop(store);
    Ok((root, actual, alias))
}

fn assert_marker(path: &Path) -> Result<()> {
    let db = reader(path)?;
    validate_detached(&db)?;
    check_standalone(&db)?;
    assert_eq!(
        db.query_row(
            "SELECT value FROM meta WHERE key='synthetic-portable'",
            [],
            |row| row.get::<_, String>(0),
        )?,
        "retained-value"
    );
    Ok(())
}

#[test]
fn export_stages_beneath_an_aliased_destination_ancestor() -> Result<()> {
    let (_root, actual, alias) = fixture()?;
    let source = actual.join("source.db");
    let before = fs::read(&source)?;
    let destination = alias.join("export.db");
    export_portable(&source, &destination)?;
    assert_marker(&actual.join("export.db"))?;
    assert_eq!(fs::read(&source)?, before);
    let exported = fs::read(&destination)?;
    assert!(export_portable(&source, &destination).is_err());
    assert_eq!(fs::read(&destination)?, exported);
    let linked = actual.join("linked-source.db");
    std::os::unix::fs::symlink(&source, &linked)?;
    assert!(export_portable(&linked, &alias.join("refused.db")).is_err());
    assert!(!actual.join("refused.db").exists());
    Ok(())
}

#[test]
fn detached_restore_stages_beneath_an_aliased_profile_ancestor() -> Result<()> {
    let (_root, actual, alias) = fixture()?;
    let backup = actual.join("export.db");
    export_portable(&actual.join("source.db"), &backup)?;
    let before = fs::read(&backup)?;
    let profile = alias.join("restored");
    let restored = restore_portable_offline(&backup, &profile)?;
    assert_eq!(restored, profile.join("detached.db"));
    assert_marker(&actual.join("restored/detached.db"))?;
    assert_eq!(fs::read(&backup)?, before);
    assert!(restore_portable_offline(&backup, &profile).is_err());
    assert_marker(&actual.join("restored/detached.db"))?;
    let linked = actual.join("linked-backup.db");
    std::os::unix::fs::symlink(&backup, &linked)?;
    assert!(restore_portable_offline(&linked, &alias.join("refused")).is_err());
    assert!(!actual.join("refused").exists());
    Ok(())
}

#[test]
fn restore_source_rejects_a_replaced_file_before_copying() -> Result<()> {
    use std::io::Read;
    let root = tempfile::tempdir()?;
    let source = root.path().join("backup.db");
    fs::write(&source, b"original backup bytes")?;
    let inspected = fs::symlink_metadata(&source)?;
    let mut original = restore_source(&source, &inspected)?;
    let retained = root.path().join("retained.db");
    fs::rename(&source, &retained)?;
    fs::write(&source, b"replacement backup bytes")?;
    assert!(restore_source(&source, &inspected).is_err());
    fs::remove_file(&source)?;
    let replacement = root.path().join("replacement.db");
    fs::write(&replacement, b"different backup bytes")?;
    std::os::unix::fs::symlink(&replacement, &source)?;
    assert!(restore_source(&source, &inspected).is_err());
    let mut bytes = Vec::new();
    original.read_to_end(&mut bytes)?;
    assert_eq!(bytes, b"original backup bytes");
    assert_eq!(fs::read(&retained)?, b"original backup bytes");
    assert_eq!(fs::read(&replacement)?, b"different backup bytes");
    Ok(())
}
