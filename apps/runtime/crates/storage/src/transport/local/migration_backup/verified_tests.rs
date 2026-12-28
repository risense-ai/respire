use super::*;
use rusqlite::{OpenFlags, TransactionBehavior::Immediate};
use std::{fs, path::PathBuf};

fn fixture() -> Result<(tempfile::TempDir, PathBuf, Connection)> {
    let dir = tempfile::tempdir()?;
    #[cfg(windows)]
    let root = respire_spawn::owner_credential::LocalSpaceNamespace::make_fixture_installation(
        dir.path(),
    )?;
    #[cfg(not(windows))]
    let root = dir.path().canonicalize()?;
    let db = Connection::open(root.join("source.db"))?;
    db.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA wal_autocheckpoint=0;
         PRAGMA user_version=1;
         CREATE TABLE access_grants(id TEXT PRIMARY KEY, token_hash TEXT);
         CREATE TABLE sync_outbox(op_id TEXT PRIMARY KEY, payload BLOB, state TEXT);
         PRAGMA wal_checkpoint(TRUNCATE);
         INSERT INTO access_grants VALUES('g','synthetic');
         INSERT INTO sync_outbox VALUES('o',X'00FF01','pending');",
    )?;
    assert!(fs::metadata(root.join("source.db-wal"))?.len() > 32);
    Ok((dir, root, db))
}

// Exact typed values for the two single-row fixture tables and their definitions.
type Manifest = (i64, String, String, String, String, Vec<u8>, String);

fn manifest(db: &Connection) -> Result<Manifest> {
    Ok(db.query_row(
        "SELECT user_version,
                (SELECT group_concat(sql, char(10) ORDER BY name) FROM sqlite_schema),
                id, token_hash, op_id, payload, state
         FROM pragma_user_version, access_grants, sync_outbox",
        [],
        |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
            ))
        },
    )?)
}

#[test]
fn wal_generation_survives_publication_and_later_ddl() -> Result<()> {
    let (_dir, root, mut db) = fixture()?;
    let expected = manifest(&db)?;
    let tx = db.transaction_with_behavior(Immediate)?;
    let backup = publish_verified_before_ddl(&tx, 2, "wal", u64::MAX, &expected, manifest)?;
    assert_eq!(
        backup,
        root.canonicalize()?.join("source.db.bak-pre-v2-wal")
    );
    tx.execute_batch("ALTER TABLE sync_outbox ADD COLUMN added TEXT; PRAGMA user_version=2;")?;
    tx.commit()?;
    let snapshot = Connection::open_with_flags(backup, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    assert_eq!(manifest(&snapshot)?, expected);
    assert_ne!(manifest(&db)?, expected);
    Ok(())
}

#[test]
fn missing_fence_low_space_and_stale_generation_stop_before_staging() -> Result<()> {
    let (_dir, root, mut db) = fixture()?;
    let expected = manifest(&db)?;
    let deferred = db.transaction()?;
    assert!(
        publish_verified_before_ddl(&deferred, 2, "blocked", u64::MAX, &expected, manifest)
            .unwrap_err()
            .to_string()
            .contains("writer exclusion")
    );
    deferred.rollback()?;
    db.execute("UPDATE sync_outbox SET payload=X'00FF02'", [])?;
    let changed = manifest(&db)?;
    let tx = db.transaction_with_behavior(Immediate)?;
    assert!(
        publish_verified_before_ddl(&tx, 2, "blocked", 0, &changed, manifest)
            .unwrap_err()
            .to_string()
            .contains("insufficient space")
    );
    assert!(
        publish_verified_before_ddl(&tx, 2, "blocked", u64::MAX, &expected, manifest)
            .unwrap_err()
            .to_string()
            .contains("generation changed")
    );
    tx.rollback()?;
    assert_eq!(manifest(&db)?, changed);
    assert!(!root.join("source.db.bak-pre-v2-blocked").try_exists()?);
    assert!(!root
        .join(".source.db.bak-pre-v2-blocked.pending")
        .try_exists()?);
    Ok(())
}

#[test]
fn divergent_writer_and_committed_snapshot_never_publish() -> Result<()> {
    let (_dir, root, mut db) = fixture()?;
    let original = manifest(&db)?;
    let tx = db.transaction_with_behavior(Immediate)?;
    tx.execute("UPDATE access_grants SET token_hash='uncommitted'", [])?;
    let changed = manifest(&tx)?;
    let error =
        publish_verified_before_ddl(&tx, 2, "split", u64::MAX, &changed, manifest).unwrap_err();
    assert!(error.to_string().contains("manifest mismatch"));
    tx.rollback()?;
    assert_eq!(manifest(&db)?, original);
    assert!(!root.join("source.db.bak-pre-v2-split").try_exists()?);
    assert!(!root
        .join(".source.db.bak-pre-v2-split.pending")
        .try_exists()?);
    Ok(())
}

#[test]
fn missing_stage_at_publication_keeps_original_generation() -> Result<()> {
    let (_dir, root, mut db) = fixture()?;
    let expected = manifest(&db)?;
    let tx = db.transaction_with_behavior(Immediate)?;
    let displaced = root.join("displaced.db");
    let result = publish_checked(&root.join("source.db"), 2, "lost", |pending| {
        let snapshot = Connection::open_with_flags(pending, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        assert_eq!(manifest(&snapshot)?, expected);
        drop(snapshot);
        fs::rename(pending, &displaced)?;
        Ok(())
    });
    assert!(result.is_err());
    assert!(displaced.is_file());
    assert!(!root.join("source.db.bak-pre-v2-lost").try_exists()?);
    tx.rollback()?;
    assert_eq!(manifest(&db)?, expected);
    Ok(())
}

#[test]
fn failed_native_publication_preserves_collision_and_allows_retry() -> Result<()> {
    let (_dir, root, mut db) = fixture()?;
    let expected = manifest(&db)?;
    let output = root.join("source.db.bak-pre-v2-retry");
    fs::write(&output, b"previous recovery evidence")?;
    let tx = db.transaction_with_behavior(Immediate)?;
    let error =
        publish_verified_before_ddl(&tx, 2, "retry", u64::MAX, &expected, manifest).unwrap_err();
    assert!(error.downcast_ref::<std::io::Error>().is_some());
    tx.rollback()?;
    assert_eq!(fs::read(&output)?, b"previous recovery evidence");
    assert!(!root
        .join(".source.db.bak-pre-v2-retry.pending")
        .try_exists()?);
    assert_eq!(manifest(&db)?, expected);
    let tx = db.transaction_with_behavior(Immediate)?;
    publish_verified_before_ddl(&tx, 2, "fresh", u64::MAX, &expected, manifest)?;
    tx.rollback()?;
    assert!(root.join("source.db.bak-pre-v2-fresh").is_file());
    Ok(())
}
