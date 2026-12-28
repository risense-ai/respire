//! Native test-process continuation of the interrupted #395 conversion.
#![cfg(test)]
use super::*;
use crate::transport::local::{LocalStore, PreviewBinding, StoreScope};
use serde_json::{json, Value};

fn archive_copy(source: &Path, root: &Path, keys: &crate::SessionKeys) -> Result<Value> {
    fs::create_dir(root)?;
    let path = root.join("rsrs.db");
    crate::service::backup_database_policy(source, &path, false)?;
    let lock = crate::lock::LibraryLock::acquire(root, std::time::Duration::ZERO)?;
    let manifest = create(root, "synthetic", "411 separate generation", keys)?;
    let archive = root.join("generation.backup");
    let mut file = private_new(&archive)?;
    backup_archive::seal_verified_snapshot(
        root,
        &lock,
        keys,
        "synthetic",
        &manifest.id,
        &mut file,
        || Ok(()),
    )?;
    file.sync_all()?;
    drop(file);
    let detached = restore_detached(
        fs::File::open(&archive)?,
        keys,
        "synthetic",
        &path.canonicalize()?,
        &root.join("separate-destination"),
    )?;
    let image = root.join("snapshots").join(format!("{}.db", manifest.id));
    assert_eq!(fs::read(&detached)?, fs::read(&image)?);
    Ok(
        json!({"source":source,"stagedSource":path,"manifest":manifest,
        "image":image,"archive":archive,"detached":detached}),
    )
}

#[test]
#[ignore = "run only through preview-recovery-rehearsal.py on disposable profiles"]
fn synthetic_child() -> Result<()> {
    let root = std::env::current_dir()?.canonicalize()?;
    for name in ["HOME", "USERPROFILE", "RSRS_DATA_DIR"] {
        assert_eq!(PathBuf::from(std::env::var(name)?).canonicalize()?, root);
    }
    let target = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).canonicalize()?;
    assert_eq!(root.parent(), Some(target.as_path()));
    let installation = root.join("owner-only-installation").canonicalize()?;
    let path = installation.join("bound.db").canonicalize()?;
    // The published #395 fixture has URK 0x2a and uses marked/unmarked envelopes.
    let keys = crate::SessionKeys::from_urk([42; 32])?;
    let action = std::env::var("PREVIEW_411_ACTION")?;
    if action == "legacy" {
        let report = archive_copy(&path, &root.join("legacy-generation"), &keys)?;
        fs::write(
            root.join("legacy.json"),
            serde_json::to_vec_pretty(&report)?,
        )?;
        return Ok(());
    }
    assert_eq!(action, "complete");
    let originals: Vec<_> = fs::read_dir(&installation)?
        .map(|entry| entry.map(|e| e.path()))
        .collect::<std::io::Result<Vec<_>>>()?
        .into_iter()
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("bound.db.bak-pre-v2-"))
        })
        .collect();
    assert!(!originals.is_empty());
    let binding = PreviewBinding::Bound {
        epoch: Some("preview"),
    };
    LocalStore::verify_preview_downgrade(&path, &originals[0], &keys, binding, |_, _| Ok(()))?;
    let private = originals
        .iter()
        .map(fs::read)
        .collect::<std::io::Result<Vec<_>>>()?;
    let store = LocalStore::open_preview(&path)?;
    let scope = StoreScope {
        installation: installation.clone(),
        profile: installation.clone(),
        database: path.clone(),
        generation: uuid::Uuid::new_v4().to_string(),
        space: "parent".into(),
        owner: "bound".into(),
    };
    store.install_store_scope(&scope, Some("synthetic-offline:no-network"))?;
    let mut edited = store.read_record("bound-000000")?.context("seed record")?;
    edited.payload.content = "offline edit Ω".repeat(257);
    edited.payload.updated_at = "2026-12-28T00:00:01Z".into();
    edited.updated_at = edited.payload.updated_at.clone();
    store.put_record(&edited)?;
    let mut record = store.read_record(&edited.id)?.context("edited record")?;
    record.id = "offline-created".into();
    record.payload.content = "offline create Ω".repeat(257);
    store.put_record(&record)?;
    record.payload.content = "offline create then edit Ω".repeat(257);
    record.updated_at = "2026-12-28T00:00:02Z".into();
    record.payload.updated_at = record.updated_at.clone();
    store.put_record(&record)?;
    let mut deleted = store.read_record("bound-000001")?.context("delete seed")?;
    deleted.deleted = true;
    deleted.updated_at = "2026-12-28T00:00:03Z".into();
    deleted.payload.updated_at = deleted.updated_at.clone();
    store.put_record(&deleted)?;
    drop(store);
    let active_before = fs::read(&path)?;
    let incomplete =
        LocalStore::verify_preview_downgrade(&path, &originals[0], &keys, binding, |_, _| Ok(()))
            .unwrap_err();
    // An actual unrepresentable legacy field must independently refuse admission.
    let unsupported = root.join("unsupported-field.db");
    crate::service::backup_database_policy(&originals[0], &unsupported, false)?;
    Connection::open(&unsupported)?
        .execute_batch("ALTER TABLE memories ADD COLUMN unsupported TEXT")?;
    let held_before = fs::read(&unsupported)?;
    let hold =
        LocalStore::verify_preview_downgrade(&path, &unsupported, &keys, binding, |_, _| Ok(()))
            .unwrap_err();
    assert_eq!(fs::read(&unsupported)?, held_before);
    assert_eq!(fs::read(&path)?, active_before);
    let store = LocalStore::open_preview(&path)?;
    for expected in [&edited, &record, &deleted] {
        let restored = store.read_record(&expected.id)?.unwrap();
        assert_eq!(
            (
                &restored.id,
                &restored.user,
                &restored.updated_at,
                restored.deleted
            ),
            (
                &expected.id,
                &expected.user,
                &expected.updated_at,
                expected.deleted
            )
        );
        assert_eq!(
            serde_json::to_value(restored.payload)?,
            serde_json::to_value(&expected.payload)?
        );
    }
    drop(store);
    let upgraded = archive_copy(&path, &root.join("upgraded-generation"), &keys)?;
    for (original, bytes) in originals.iter().zip(private) {
        assert_eq!(fs::read(original)?, bytes);
    }
    assert_eq!(path.canonicalize()?, path);
    fs::write(
        root.join("complete.json"),
        serde_json::to_vec_pretty(&json!({
            "upgraded":upgraded,"originals":originals,"unsupported":unsupported,
            "unsupportedHold":format!("{hold:#}"),"incompleteHold":format!("{incomplete:#}"),
            "selectedDatabase":path,
            "activePublisher":"UNTESTED: storage fixture does not publish active-space selection"
        }))?,
    )?;
    Ok(())
}
