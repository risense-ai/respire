#![cfg(test)]

use super::*;
use std::{fs, sync::mpsc::sync_channel, thread};

fn stage_names(profile: &Path) -> Result<Vec<PathBuf>> {
    let mut matches = Vec::new();
    for entry in fs::read_dir(profile)? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().starts_with(".backup-export-") {
            matches.push(entry.path());
        }
    }
    Ok(matches)
}

fn fixture() -> Result<(tempfile::TempDir, std::path::PathBuf, LocalStore)> {
    let dir = tempfile::tempdir()?;
    let profile = fixture_root(&dir)?;
    let store = LocalStore::open(&profile.join("test.db"))?;
    store.connection.execute_batch(
        "PRAGMA journal_mode=WAL;
         INSERT INTO meta(key,value) VALUES ('fixture-key','admitted-value');",
    )?;
    Ok((dir, profile, store))
}

#[test]
fn real_concurrent_wal_write_does_not_change_exported_snapshot() -> Result<()> {
    let (_dir, profile, store) = fixture()?;
    let source = store.prepare_backup_export(&profile)?;
    let (ready, snapshot_admitted) = sync_channel(0);
    let (resume, copied) = sync_channel(0);
    let worker = thread::spawn(move || {
        let mut checks = 0;
        source.copy(|| {
            checks += 1;
            if checks == 2 {
                ready.send(())?;
                copied.recv_timeout(Duration::from_secs(5))?;
            }
            Ok(())
        })
    });
    snapshot_admitted.recv_timeout(Duration::from_secs(5))?;
    let writer = Connection::open(profile.join("test.db"))?;
    writer.execute("UPDATE meta SET value='later-value' WHERE key='fixture-key'", [])?;
    resume.send(())?;
    let copy = worker.join().map_err(|_| anyhow::anyhow!("backup worker failed"))??;
    let path = copy.checked_path()?;
    assert_eq!(stage_names(&profile)?, [path.clone()]);
    let exported = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let value: String = exported.query_row("SELECT value FROM meta WHERE key='fixture-key'", [], |r| r.get(0))?;
    assert_eq!(value, "admitted-value");
    drop(exported);
    drop(copy);
    assert!(stage_names(&profile)?.is_empty());
    Ok(())
}

#[test]
fn revocation_after_capture_and_small_budget_remove_only_owned_stage() -> Result<()> {
    let (_dir, profile, store) = fixture()?;
    let unrelated = profile.join("unrelated.db");
    fs::write(&unrelated, b"fixture contents")?;
    let source = store.prepare_backup_export(&profile)?;
    assert!(source.copy_with_limit(1, || Ok(())).is_err());
    assert!(stage_names(&profile)?.is_empty());
    let source = store.prepare_backup_export(&profile)?;
    let mut checks = 0;
    let error = source.copy(|| {
        checks += 1;
        ensure!(checks < 2, "fixture bearer revoked");
        Ok(())
    }).err().context("revoked copy unexpectedly completed")?;
    assert_eq!(error.to_string(), "fixture bearer revoked");
    assert!(stage_names(&profile)?.is_empty());
    assert_eq!(fs::read(unrelated)?, b"fixture contents");
    Ok(())
}

#[test]
fn moved_space_no_longer_releases_its_retained_stage_path() -> Result<()> {
    let parent = tempfile::tempdir()?;
    let account_root = fixture_root(&parent)?;
    let profile = account_root.join("child");
    fs::create_dir(&profile)?;
    let store = LocalStore::open(&profile.join("test.db"))?;
    let copy = store.prepare_backup_export(&account_root)?.copy(|| Ok(()))?;
    assert_eq!(copy.checked_path()?.parent(), Some(account_root.as_path()));
    assert_eq!(stage_names(&account_root)?.len(), 1);
    assert!(stage_names(&profile)?.is_empty());
    drop(store);
    let retired = account_root.join("retired");
    fs::rename(&profile, &retired)?;
    assert!(copy.checked_path().is_err());
    fs::create_dir(&profile)?;
    let new_store = LocalStore::open(&profile.join("test.db"))?;
    assert!(copy.checked_path().is_err(), "new directory cannot inherit the retired source");
    drop(copy);
    assert!(stage_names(&account_root)?.is_empty());
    assert!(stage_names(&retired)?.is_empty());
    assert!(retired.join("test.db").is_file());
    assert!(profile.join("test.db").is_file());
    drop(new_store);
    Ok(())
}

#[test]
fn replaced_stage_is_not_removed_as_if_it_were_the_owned_copy() -> Result<()> {
    let (_dir, profile, store) = fixture()?;
    let account = profile;
    let copy = store.prepare_backup_export(&account)?.copy(|| Ok(()))?;
    let stage = copy.checked_path()?;
    let moved = account.join("owned-moved-stage");
    fs::rename(&stage, &moved)?;
    fs::write(&stage, b"independent replacement")?;
    assert!(copy.checked_path().is_err());
    drop(copy);
    assert_eq!(fs::read(stage)?, b"independent replacement");
    assert!(moved.is_file());
    Ok(())
}

#[test]
fn linked_source_is_refused_without_removing_either_name() -> Result<()> {
    let (_dir, profile, store) = fixture()?;
    let original = profile.join("test.db");
    let alias = profile.join("independent-source-link");
    fs::hard_link(&original, &alias)?;
    assert!(store.prepare_backup_export(&profile).is_err());
    assert!(original.is_file() && alias.is_file());
    assert!(stage_names(&profile)?.is_empty());
    fs::remove_file(alias)?;
    let copy = store.prepare_backup_export(&profile)?.copy(|| Ok(()))?;
    assert!(copy.checked_path()?.is_file());
    Ok(())
}

#[cfg(windows)]
#[test]
fn serving_windows_path_uses_the_existing_canonical_backup_target() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let profile = fixture_root(&dir)?;
    let native = profile.to_str().and_then(|path| path.strip_prefix(r"\\?\"))
        .context("fixture needs its canonical Windows path")?;
    let store = LocalStore::open(&Path::new(native).join("serving.db"))?;
    assert_eq!(store.backup_target()?, profile.join("serving.db"));
    let copy = store.prepare_backup_export(&profile)?.copy(|| Ok(()))?;
    assert!(copy.checked_path()?.is_file());
    Ok(())
}

fn fixture_root(dir: &tempfile::TempDir) -> Result<std::path::PathBuf> {
    #[cfg(windows)]
    return Ok(respire_spawn::owner_credential::LocalSpaceNamespace::make_fixture_installation(
        &dir.path().canonicalize()?,
    )?);
    #[cfg(not(windows))]
    Ok(dir.path().canonicalize()?)
}
