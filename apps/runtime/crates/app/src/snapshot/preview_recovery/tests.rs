#![cfg(test)]

use super::*;
use crate::transport::local::{register_witness_functions, PreviewBinding, PreviewUpgrade};
use crate::SessionKeys;
use serde_json::json;

fn installation(dir: &tempfile::TempDir) -> Result<PathBuf> {
    #[cfg(windows)]
    return Ok(
        respire_spawn::owner_credential::LocalSpaceNamespace::make_fixture_installation(
            &dir.path().canonicalize()?,
        )?,
    );
    #[cfg(not(windows))]
    Ok(dir.path().canonicalize()?)
}

pub(crate) fn seed(path: &Path, keys: &SessionKeys, id: &str) -> Result<()> {
    drop(LocalStore::open(path)?);
    let db = Connection::open(path)?;
    register_witness_functions(&db)?;
    for suffix in ["created", "edited"] {
        let raw = json!({"title":"title","kind":"context","tags":"","content":"Ω".repeat(501)+suffix,
            "user":"inner","computer":"","project":"","created_at":"created","updated_at":"clock",
            "see_also":["other","other"],"future":{"nullable":null}});
        let (nonce, cipher) = keys.encrypt_content(&raw.to_string())?;
        db.execute("INSERT INTO memories(id,user,updated_at,ciphertext,nonce,dirty,title,kind,created_at,importance)
            VALUES(?1,'route','outer',?2,?3,1,'title','context','created','normal')
            ON CONFLICT(id) DO UPDATE SET ciphertext=excluded.ciphertext,nonce=excluded.nonce",
            rusqlite::params![id,cipher,nonce])?;
    }
    db.execute_batch(
        "INSERT INTO memories(id,deleted,dirty) VALUES('removed',1,0);
        INSERT INTO access_grants VALUES('grant','private','one','synthetic','now',0)",
    )?;
    Ok(())
}

pub(crate) fn upgrade(path: &Path, keys: &SessionKeys) -> Result<PathBuf> {
    LocalStore::upgrade_preview(
        path,
        |_| {
            Ok(PreviewUpgrade {
                keys,
                backup_budget: u64::MAX,
                binding: PreviewBinding::Device,
                uncaptured: &[],
            })
        },
        |_, _| Ok(()),
    )?
    .context("expected a legacy image")
}

fn archive(root: &Path, keys: &SessionKeys) -> Result<Vec<u8>> {
    let lock = crate::lock::LibraryLock::acquire(root, std::time::Duration::ZERO)?;
    let snapshot = create(root, "alice", "fixture", keys)?;
    let mut bytes = Vec::new();
    backup_archive::seal_verified_snapshot(
        root,
        &lock,
        keys,
        "alice",
        &snapshot.id,
        &mut bytes,
        || Ok(()),
    )?;
    Ok(bytes)
}

#[test]
fn command_requires_handoff_for_preview_and_keys_for_legacy() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    let path = root.join("rsrs.db");
    drop(LocalStore::create_preview(&path)?);
    let error = create_for_command(&root, "", || panic!("unexpected unlock")).unwrap_err();
    assert!(error.to_string().contains("store handoff required"));
    assert!(!root.join("snapshots").exists());

    let legacy = tempfile::tempdir()?;
    let root = legacy.path().canonicalize()?;
    let keys = SessionKeys::from_urk([42; 32])?;
    seed(&root.join("rsrs.db"), &keys, "one")?;
    assert!(create_for_command(&root, "", || anyhow::bail!("locked")).is_err());
    let created = create_for_command(&root, "", || SessionKeys::from_urk([42; 32]))?;
    verify_backup(&root, &created.id, &keys)?;
    assert!(verify_backup(&root, &created.id, &SessionKeys::from_urk([43; 32])?).is_err());
    Ok(())
}

#[test]
fn native_snapshot_preserves_wal_and_restores_only_detached() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    let path = root.join("rsrs.db");
    let store = crate::test_store::create(&path, "local-owner")?;
    let db = Connection::open(&path)?;
    db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
    let before = fs::read(&path)?;
    let content = "Ω".repeat(1024) + " committed tail";
    let mut record = respire_protocol::LocalRecord {
        id: "one".into(),
        user: "local-owner".into(),
        updated_at: "2026-01-01T00:00:00Z".into(),
        deleted: false,
        payload: serde_json::from_value(json!({
            "title":"offline", "kind":"context", "tags":"", "content":content,
            "user":"local-owner", "updated_at":"now", "computer":"", "project":"", "created_at":""
        }))?,
    };
    store.put_record(&record)?;
    db.execute_batch(
        "INSERT INTO access_grants VALUES('grant','reader','one','private-hash','now',0)",
    )?;
    assert_eq!(fs::read(&path)?, before);
    let snapshot = create_for_command(&root, "wal", || panic!("unexpected unlock"))?;
    assert_eq!(fs::read(&path)?, before);
    assert_eq!(snapshot.entries, 1);
    let id = &snapshot.id;
    let image = root.join("snapshots").join(format!("{id}.db"));
    let recovery = fs::read(&image)?;
    record.payload.content = "later edit".into();
    store.put_record(&record)?;
    let offline = root.join("offline");
    let restore = |dest: &Path| restore_native_detached(&root, id, "local-owner", &path, dest);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&image)?.permissions().mode() & 0o077, 0);
        fs::set_permissions(&image, fs::Permissions::from_mode(0o644))?;
        let error = restore(&offline).unwrap_err();
        assert!(error.to_string().contains("snapshot file is not private"));
        assert!(!offline.exists());
        assert_eq!(fs::read(&image)?, recovery);
        fs::set_permissions(&image, fs::Permissions::from_mode(0o600))?;
    }
    assert!(restore(&root).is_err());
    assert!(restore_native_detached(&root, id, "other", &path, &offline).is_err());
    assert!(restore_native_detached(&root, id, "local-owner", &image, &offline).is_err());
    let detached = restore(&offline).context("restore private native snapshot offline")?;
    assert!(restore(&offline).is_err());
    assert_eq!(fs::read(&detached)?, recovery);
    let reader = Connection::open_with_flags(&detached, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let full: String = reader.query_row(
        "SELECT content FROM memory_entries WHERE id='one'",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(full, content);
    assert!(!reader.prepare("SELECT 1 FROM access_grants")?.exists([])?);
    assert!(!reader
        .prepare("SELECT 1 FROM sqlite_schema WHERE name='snapshot_key_check'")?
        .exists([])?);
    assert!(LocalStore::open_read_only(&detached)?
        .local_owner()
        .is_err());
    assert_eq!(fs::read_dir(&offline)?.count(), 1);
    assert_eq!(
        store.read_record("one")?.unwrap().payload.content,
        "later edit"
    );
    assert!(db
        .prepare("SELECT 1 FROM access_grants WHERE token_hash='private-hash'")?
        .exists([])?);
    assert_eq!(fs::read(&image)?, recovery);
    // Substitute a valid but different portable database under the original manifest.
    let other = create_for_command(&root, "later", || panic!("unexpected unlock"))?;
    fs::copy(
        root.join("snapshots").join(format!("{}.db", other.id)),
        &image,
    )?;
    let invalid = root.join("invalid");
    assert!(restore(&invalid).is_err());
    assert!(!invalid.exists());
    assert_eq!(list_report(&root)?.problems[0].id, *id);
    assert_eq!(fs::read(&detached)?, recovery);
    Ok(())
}

#[test]
fn separate_archives_and_old_writer_isolation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = installation(&dir)?;
    let path = root.join("rsrs.db");
    let keys = SessionKeys::from_urk([42; 32])?;
    seed(&path, &keys, "one")?;
    let old = archive(&root, &keys)?;
    let private = upgrade(&path, &keys)?;
    let upgraded = Connection::open(&path)?;
    register_witness_functions(&upgraded)?;
    upgraded.execute(
        "UPDATE memories SET content='offline edit' WHERE id='one'",
        [],
    )?;
    drop(upgraded);
    let new = archive(&root, &keys)?;
    // The live database is not a private snapshot. Compare its bytes directly.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
        assert!(digest_file(&path).is_err());
    }
    let before = fs::read(&path)?;
    let old_copy = restore_detached(old.as_slice(), &keys, "alice", &path, &root.join("old"))?;
    let new_copy = restore_detached(new.as_slice(), &keys, "alice", &path, &root.join("new"))?;
    assert_eq!(inventory(&old_copy)?, (2, 1));
    assert_eq!(inventory(&new_copy)?, (2, 2));
    assert!(Connection::open(&new_copy)?
        .prepare("SELECT 1 FROM memory_entries WHERE id='one' AND content='offline edit'",)?
        .exists([])?);
    for image in [&path, &private] {
        assert!(Connection::open(image)?
            .prepare("SELECT 1 FROM access_grants WHERE id='grant'")?
            .exists([])?);
    }
    assert!(restore_detached(old.as_slice(), &keys, "alice", &path, &root.join("new")).is_err());
    assert!(restore_detached(
        old.as_slice(),
        &keys,
        "alice",
        &private,
        &root.join("wrong")
    )
    .is_err());
    assert!(restore_detached(
        &new[..new.len() - 1],
        &keys,
        "alice",
        &path,
        &root.join("short")
    )
    .is_err());
    let current = digest_file(&new_copy)?;
    assert!(LocalStore::open(&new_copy).is_err());
    let writer = LocalStore::open(&old_copy)?;
    assert!(writer.restore_from_verified_stage(&new_copy).is_err());
    let mislabeled = root.join("mislabeled.db");
    crate::service::backup_database_policy(&new_copy, &mislabeled, false)?;
    Connection::open(&mislabeled)?.execute_batch("PRAGMA user_version=1")?;
    assert!(LocalStore::open(&mislabeled).is_err());
    assert!(LocalStore::open_existing(&mislabeled).is_err());
    assert!(writer.restore_from_verified_stage(&mislabeled).is_err());
    drop(writer);
    Connection::open(&old_copy)?.execute_batch("DELETE FROM sync_outbox")?;
    assert_eq!(digest_file(&new_copy)?, current);
    assert_eq!(fs::read(&path)?, before);
    Ok(())
}

#[test]
fn reconcile_v2_ack_and_retry_child_without_replaying_parent() -> Result<()> {
    use crate::transport::protocol::Receipt;
    let dir = tempfile::tempdir()?;
    let root = installation(&dir)?;
    let path = root.join("rsrs.db");
    let keys = SessionKeys::from_urk([37; 32])?;
    seed(&path, &keys, "one")?;
    let writer = LocalStore::open_existing(&path)?;
    writer.begin_sync_epoch("epoch")?;
    let pending = writer.outgoing()?;
    assert_eq!(pending.len(), 2);
    assert_eq!(pending[1].parent_op_id.as_ref(), Some(&pending[0].op_id));
    drop(writer);
    let binding = PreviewBinding::Bound {
        epoch: Some("epoch"),
    };
    let original = LocalStore::upgrade_preview(
        &path,
        |_| {
            Ok(PreviewUpgrade {
                keys: &keys,
                backup_budget: u64::MAX,
                binding,
                uncaptured: &[],
            })
        },
        |_, _| Ok(()),
    )?
    .unwrap();
    let candidate = root.join("v2-recovery.db");
    crate::service::backup_database_policy(&original, &candidate, false)?;
    let verify =
        || LocalStore::verify_preview_downgrade(&path, &candidate, &keys, binding, |_, _| Ok(()));
    verify()?;
    let ack = Receipt {
        op_id: pending[0].op_id.clone(),
        status: "applied".into(),
        stored_rev: 7,
        head_rev: 7,
    };
    let current = Connection::open(&path)?;
    current.execute(
        "UPDATE sync_outbox SET state='applied' WHERE op_id=?1",
        [&ack.op_id],
    )?;
    let head = |db: &Connection| -> Result<()> {
        db.execute(
            "INSERT INTO sync_remote_heads(id,rev,wire,op_id) VALUES('one',7,?1,?2)",
            rusqlite::params![serde_json::to_string(&pending[0].blob)?, ack.op_id],
        )?;
        db.execute("INSERT INTO sync_inbox(epoch,rev,id,status,op_id,wire) VALUES('epoch',8,'one','conflict_saved',?1,?2)",
            rusqlite::params![pending[1].op_id, serde_json::to_string(&pending[1].blob)?])?;
        Ok(())
    };
    head(&current)?;
    assert!(verify().is_err());
    let legacy = LocalStore::open_existing(&candidate)?;
    assert_eq!(
        legacy.acknowledge(&pending[..1], std::slice::from_ref(&ack), false)?,
        1
    );
    assert!(verify().is_err());
    let copy = Connection::open(&candidate)?;
    head(&copy)?;
    // Independent head inserts rotate the review CAS. Recovery must retain
    // the selected generation's exact revision as well as the head bytes.
    assert!(verify().is_err());
    let revision: String = current.query_row(
        "SELECT value FROM meta WHERE key='memory_revision_v1'",
        [],
        |row| row.get(0),
    )?;
    copy.execute(
        "UPDATE meta SET value=?1 WHERE key='memory_revision_v1'",
        [revision],
    )?;
    verify()?;
    drop(legacy);
    let retry = LocalStore::open_existing(&candidate)?.outgoing()?;
    assert_eq!(
        serde_json::to_vec(&retry)?,
        serde_json::to_vec(&pending[1..])?
    );
    assert_eq!(LocalStore::open_read_only(&original)?.outgoing()?.len(), 2);
    Ok(())
}

#[test]
fn compare_private_history_and_hold_each_loss() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = installation(&dir)?;
    let path = root.join("rsrs.db");
    let keys = SessionKeys::from_urk([42; 32])?;
    seed(&path, &keys, "one")?;
    let old = upgrade(&path, &keys)?;
    let verify = |candidate: &Path| {
        LocalStore::verify_preview_downgrade(
            &path,
            candidate,
            &keys,
            PreviewBinding::Device,
            |_, _| Ok(()),
        )
    };
    verify(&old)?;
    let candidate = root.join("reconciled.db");
    crate::service::backup_database_policy(&old, &candidate, false)?;
    let original = digest_file(&old)?;
    for sql in [
        "INSERT INTO sync_base VALUES('acked',7)",
        "INSERT INTO sync_recovery_intents VALUES('epoch',5,7,'intent')",
        "INSERT INTO sync_conflict_analysis VALUES('epoch',5,'edit',7,'concurrent')",
        "INSERT INTO sync_resolution_outbox VALUES('epoch',5,'keep',7,NULL)",
    ] {
        Connection::open(&path)?.execute_batch(sql)?;
        assert!(verify(&candidate).is_err());
        Connection::open(&candidate)?.execute_batch(sql)?;
        verify(&candidate)?;
    }
    // Keep the live-source oracle independent of the private-snapshot guard.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
        assert!(digest_file(&path).is_err());
    }
    let current = fs::read(&path)?;
    for (index, sql) in [
        "DELETE FROM sync_outbox WHERE seq=1",
        "UPDATE sync_outbox SET parent_op_id=NULL WHERE seq=2",
        "UPDATE sync_outbox SET nonce='lost' WHERE seq=1",
        "DELETE FROM memories WHERE id='removed'",
        "DELETE FROM access_grants",
        "UPDATE sync_base SET rev=8",
        "DELETE FROM sync_recovery_intents",
        "ALTER TABLE memories ADD COLUMN unsupported TEXT",
    ]
    .iter()
    .enumerate()
    {
        let broken = root.join(format!("missing-{index}.db"));
        crate::service::backup_database_policy(&candidate, &broken, false)?;
        let db = Connection::open(&broken)?;
        register_witness_functions(&db)?;
        db.execute_batch(sql)?;
        drop(db);
        assert!(verify(&broken).is_err(), "{sql}");
    }
    assert_eq!(digest_file(&old)?, original);
    assert_eq!(fs::read(&path)?, current);
    verify(&candidate)?;
    // Native post-upgrade changes have no verified legacy delivery envelope.
    // Each delta must survive the hold, including the mixed final state.
    let db = Connection::open(&path)?;
    register_witness_functions(&db)?;
    for change in [
        "INSERT INTO memories(id,content,payload_user,payload_updated_at,dirty,parent_id) VALUES('offline','created','inner','now',0,'one')",
        r#"UPDATE memories SET content='edited', extensions='{"unknown":true}' WHERE id='offline'"#,
        "UPDATE memories SET deleted=1 WHERE id='offline'",
    ] {
        db.execute_batch(change)?;
        assert!(verify(&candidate).is_err());
    }
    assert!(db.prepare("SELECT 1 FROM memories WHERE id='offline' AND deleted=1 AND content='edited' AND parent_id='one' AND json_extract(extensions,'$.unknown')=1")?.exists([])?);
    assert_eq!(digest_file(&old)?, original);
    Ok(())
}
