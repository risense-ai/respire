#![cfg(test)]

use super::*;
use crate::transport::local::{register_witness_functions, StoreScope};
use respire_protocol::LocalRecord;
use serde_json::json;

fn fixture(root: &Path) -> Result<(LocalStore, StoreScope)> {
    fixture_at(root, root)
}

fn fixture_at(root: &Path, database_dir: &Path) -> Result<(LocalStore, StoreScope)> {
    let path = database_dir.join("live.db");
    let store = LocalStore::create_preview(&path)?;
    let scope = StoreScope {
        installation: root.to_owned(),
        profile: root.to_owned(),
        database: path.canonicalize()?,
        generation: uuid::Uuid::new_v4().to_string(),
        space: "parent".into(),
        owner: "synthetic-owner".into(),
    };
    store.install_store_scope(&scope, Some("synthetic-offline-destination"))?;
    put(&store, "original", "committed WAL body")?;
    store.connection.execute_batch(
        "INSERT INTO access_grants VALUES('grant','private','original','synthetic-secret','today',0)",
    )?;
    Ok((store, scope))
}

fn put(store: &LocalStore, id: &str, content: &str) -> Result<()> {
    let record = LocalRecord {
        id: id.into(),
        user: "synthetic-owner".into(),
        updated_at: "2026-01-01T00:00:00Z".into(),
        deleted: false,
        payload: serde_json::from_value(json!({"title":"title","kind":"context","tags":"",
            "content":content,"user":"synthetic-owner","updated_at":"now","created_at":"today",
            "computer":"","project":""}))?,
    };
    store.put_record_checked(&record, &store.memory_revision()?)?;
    Ok(())
}

fn archive(store: &LocalStore, path: &Path) -> Result<()> {
    let mut copy = Connection::open(path)?;
    copy_and_check(&store.connection, &mut copy)?;
    copy.execute_batch("PRAGMA journal_mode=DELETE; DELETE FROM access_grants;
        CREATE TABLE snapshot_key_check(singleton INTEGER PRIMARY KEY CHECK(singleton=1),nonce TEXT NOT NULL,ciphertext TEXT NOT NULL)")?;
    Ok(())
}

fn root(dir: &tempfile::TempDir) -> Result<std::path::PathBuf> {
    #[cfg(windows)]
    return Ok(
        respire_spawn::owner_credential::LocalSpaceNamespace::make_fixture_installation(
            &dir.path().canonicalize()?,
        )?,
    );
    #[cfg(not(windows))]
    Ok(dir.path().canonicalize()?)
}

fn ids(db: &Connection) -> Result<Vec<String>> {
    Ok(db
        .prepare("SELECT id FROM memory_entries ORDER BY id")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

#[test]
fn preview_restore_preserves_private_evidence_and_reopens_keylessly() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = root(&dir)?;
    let (store, scope) = fixture(&root)?;
    let staged = root.join("portable.db");
    archive(&store, &staged)?;
    let archive_bytes = std::fs::read(&staged)?;
    put(&store, "newer", "newer pending work retained privately")?;
    let before_queue: Vec<(String, Vec<u8>)> = store
        .connection
        .prepare("SELECT op_id,local_payload FROM sync_outbox ORDER BY seq")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    assert!(store.restore_from_verified_stage(&staged).is_err());
    let outcome =
        store.restore_preview_from_verified_stage(&staged, &root, &scope.owner, "synthetic-archive")?;
    assert!(outcome.post_commit_warning.is_none());
    assert_eq!(ids(&store.connection)?, ["original"]);
    assert!(store.bound_to(&scope, &scope.owner, "synthetic-offline-destination")?);
    assert!(!store
        .connection
        .prepare("SELECT 1 FROM access_grants")?
        .exists([])?);
    assert!(store
        .connection
        .prepare("SELECT 1 FROM meta WHERE key='snapshot_sync_quarantine_v1'")?
        .exists([])?);
    assert!(store.witness_verify()?.intact);
    assert_eq!(
        store.snapshot_quarantine_id()?.as_deref(),
        Some("synthetic-archive")
    );
    assert!(store.ensure_snapshot_sync_allowed().is_err());
    let recovery = std::fs::read_dir(&root)?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .contains(".bak-pre-v2-http-restore-")
        })
        .unwrap();
    let backup = Connection::open_with_flags(&recovery, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    assert_eq!(ids(&backup)?, ["newer", "original"]);
    assert_eq!(
        backup.query_row("SELECT token_hash FROM access_grants", [], |r| r
            .get::<_, String>(0))?,
        "synthetic-secret"
    );
    let recovered_queue: Vec<(String, Vec<u8>)> = backup
        .prepare("SELECT op_id,local_payload FROM sync_outbox ORDER BY seq")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    assert_eq!(recovered_queue, before_queue);
    assert_eq!(std::fs::read(&staged)?, archive_bytes);
    drop(store);
    let reopened = LocalStore::open_preview(&scope.database)?;
    assert_eq!(ids(&reopened.connection)?, ["original"]);
    assert_eq!(reopened.verified_store_owner(&scope)?, scope.owner);
    put(&reopened, "after-restart", "keyless local write")?;
    Ok(())
}

#[test]
fn preview_restore_refuses_foreign_stale_bound_granted_and_damaged_archives() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = root(&dir)?;
    let (store, scope) = fixture(&root)?;
    let staged = root.join("portable.db");
    archive(&store, &staged)?;
    let before = ids(&store.connection)?;
    assert!(store
        .restore_preview_from_verified_stage(&staged, &root, "other-owner", "synthetic-archive")
        .is_err());
    assert!(store.restore_preview_from_verified_stage(&staged, &root.join("foreign-custody"), &scope.owner, "synthetic-archive").is_err());
    for sql in [
        "UPDATE meta SET value=json_set(value,'$.scope.generation','stale') WHERE key='preview.store.scope.v1'",
        "UPDATE meta SET value=json_set(value,'$.scope.owner','other') WHERE key='preview.store.scope.v1'",
        "UPDATE meta SET value=json_set(value,'$.scope.database','foreign.db') WHERE key='preview.store.scope.v1'",
        "UPDATE meta SET value=json_set(value,'$.destination.address','foreign') WHERE key='preview.store.scope.v1'",
        "INSERT INTO access_grants VALUES('grant','private','original','foreign-grant','today',0)",
        "PRAGMA user_version=1",
        "PRAGMA user_version=3",
        "UPDATE witness_log SET after_digest='tampered' WHERE seq=1",
    ] {
        let broken = root.join("broken.db");
        let mut copy = Connection::open(&broken)?;
        copy_and_check(&Connection::open(&staged)?, &mut copy)?;
        register_witness_functions(&copy)?;
        copy.execute_batch(sql)?;
        drop(copy);
        assert!(store.restore_preview_from_verified_stage(&broken, &root, &scope.owner, "synthetic-archive").is_err(), "{sql}");
        assert_eq!(ids(&store.connection)?, before);
        std::fs::remove_file(&broken)?;
    }
    assert_eq!(
        std::fs::read_dir(&root)?
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.file_name().to_string_lossy().contains("http-restore"))
            .count(),
        0
    );
    Ok(())
}

#[path = "backup_restore_interruptions.rs"]
pub(super) mod interruptions;
pub(super) use interruptions::boundary;
