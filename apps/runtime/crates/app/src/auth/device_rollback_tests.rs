#![cfg(test)]

use super::*;
use crate::snapshot::preview_recovery::tests::{seed, upgrade};

#[test]
fn preview_recovery_device_set() -> Result<()> {
    const CHILD: &str = "RESPIRE_TEST_PRIVATE_ROLLBACK_ROOT";
    let Some(root) = std::env::var_os(CHILD) else {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        #[cfg(windows)]
        let root = LocalSpaceNamespace::make_fixture_installation(&root)?;
        let output = std::process::Command::new(std::env::current_exe()?)
            .args(["preview_recovery_device_set", "--nocapture"])
            .env(CHILD, &root)
            .env("RSRS_DATA_DIR", &root)
            .env("HOME", dir.path())
            .env("USERPROFILE", dir.path())
            .output()?;
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return Ok(());
    };
    let root = PathBuf::from(root);
    assert_eq!(service::main_data_dir().canonicalize()?, root);
    let keys = SessionKeys::from_urk([82; 32])?;
    let vault = RuntimeLibrary::legacy(&keys, "alice", &root);
    let lock = LibraryLock::acquire(&root, LOCK_WAIT)?;
    let parent = root.join("rsrs.db");
    seed(&parent, &keys, "parent")?;
    // Reproduce the v1 writer's sealed claims before Preview admission. The
    // current draft's create_device_space reads structured columns on v1.
    let area = LocalSpaceNamespace::open(&root)?;
    let installation = Uuid::new_v4();
    let installed =
        area.installation(&installation.simple().to_string(), *installation.as_bytes())?;
    let create = |name: &str| -> Result<String> {
        let id = Uuid::new_v4();
        let child = area.fresh(&id.simple().to_string())?;
        let child_lock = LibraryLock::acquire(child.path(), LOCK_WAIT)?;
        drop(LocalStore::open(&child.path().join("onememory.db"))?);
        drop(child_lock);
        let claim = Claim {
            version: 1,
            generation: None,
            installation: Uuid::from_bytes(installed).to_string(),
            profile: root.clone(),
            account: "alice".into(),
            space: id.to_string(),
            name: name.into(),
        };
        let key = crypto::derive_subkey(&keys.urk, DOMAIN)?;
        let (nonce, sealed) = crypto::encrypt_bytes(&key, &serde_json::to_vec(&claim)?)?;
        child.publish(&serde_json::to_vec(&[nonce, sealed])?, |_| Ok(()))?;
        Ok(format!("local-{}", id.simple()))
    };
    let alpha = create("first")?;
    let beta = create("second")?;
    let patch = |id: &str, alias: &str, selected| {
        vault.patch_device_space(
            &lock,
            id,
            DeviceSpacePatch {
                name: Some(alias.into()),
                active: Some(selected),
            },
            || true,
        )
    };
    patch(&alpha, "alpha", false)?;
    patch(&beta, "beta", true)?;
    let mut paths = BTreeMap::new();
    for id in [&alpha, &beta] {
        let path = area
            .with_library_receipt(
                &id_from_path(id).unwrap().simple().to_string(),
                |_| true,
                |dir| dir.join("onememory.db"),
            )?
            .unwrap();
        seed(&path, &keys, id)?;
        paths.insert(id.clone(), path);
    }
    let original = vault.preview_device_rollback(&lock)?;
    let recovery = root.join("private-rollback");
    std::fs::create_dir(&recovery)?;
    let restore = |path: &Path, id: &str| -> Result<PathBuf> {
        let backup = upgrade(path, &keys)?;
        let candidate = recovery.join(format!("{id}.db"));
        crate::service::backup_database_policy(&backup, &candidate, false)?;
        drop(LocalStore::open_read_only(&candidate)?);
        Ok(candidate)
    };
    let parent_image = restore(&parent, "parent")?;
    let mut children = BTreeMap::new();
    for (id, path) in paths {
        children.insert(id.clone(), restore(&path, &id)?);
    }
    let verify = |images: &BTreeMap<String, PathBuf>| {
        vault.verify_preview_device_rollback(
            &lock,
            &original,
            &parent_image,
            PreviewBinding::Device,
            images,
            |_, _| Ok(()),
        )
    };
    verify(&children)?;
    let mut wrong = children.clone();
    wrong.remove(&beta);
    assert!(verify(&wrong).is_err());
    wrong.insert(beta.clone(), children[&alpha].clone());
    assert!(verify(&wrong).is_err());
    assert_eq!(vault.active_device_space(&lock)?, Some(beta.clone()));
    for (id, alias) in [(&alpha, "alpha"), (&beta, "beta")] {
        let space = vault.get_device_space(&lock, id)?.unwrap();
        assert_eq!(space.name, alias);
        assert_eq!(space.active, id == &beta);
        let db = rusqlite::Connection::open(&children[id])?;
        assert_eq!(
            db.query_row::<i64, _, _>(
                "SELECT count(*) FROM sync_outbox WHERE id=?1 AND state='pending'",
                [id],
                |r| r.get(0)
            )?,
            2
        );
    }
    patch(&alpha, "renamed", true)?;
    assert!(verify(&children).is_err());
    Ok(())
}
