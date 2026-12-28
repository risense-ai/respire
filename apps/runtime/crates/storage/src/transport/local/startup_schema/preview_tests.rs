#![cfg(test)]

use super::*;
use respire_protocol::LocalRecord;
use serde_json::json;
use std::fs;

#[test]
fn fresh_preview_writes_and_restarts_without_legacy_maintenance() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("fresh.db");
    assert!(LocalStore::open_preview(&path).is_err());
    assert!(!path.exists());
    let store = LocalStore::create_preview(&path)?;
    assert!(store.has_structured_records()?);
    let root = dir.path().canonicalize()?;
    store.install_store_scope(&crate::transport::local::StoreScope {
        installation: root.clone(), profile: root, database: path.canonicalize()?,
        owner: "owner".into(), generation: "one".into(), space: "parent".into(),
    }, None)?;
    let mut record = LocalRecord {
        id: "local".into(),
        user: "owner".into(),
        updated_at: "outer".into(),
        deleted: false,
        payload: serde_json::from_value(json!({"title":"first","kind":"context","tags":"",
            "content":"long".repeat(200), "user":"author","computer":"","project":"",
            "created_at":"created","updated_at":"clock"}))?,
    };
    store.put_record(&record)?;
    drop(store);
    let store = LocalStore::open_existing(&path)?;
    assert_eq!(
        store.read_record("local")?.unwrap().payload.content,
        record.payload.content
    );
    record.payload.content.push_str(" edited");
    store.put_record(&record)?;
    let revision = store.memory_revision()?;
    store.connection.execute_batch("CREATE TABLE IF NOT EXISTS diary_sources(id TEXT PRIMARY KEY, source TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS diary_artifacts(id TEXT PRIMARY KEY, source_id TEXT NOT NULL, generation TEXT NOT NULL, artifact BLOB NOT NULL);
        CREATE INDEX IF NOT EXISTS idx_diary_artifacts_source_id ON diary_artifacts(source_id)")?;
    drop(store);
    for open in [
        LocalStore::open_preview,
        LocalStore::open,
        LocalStore::open_existing,
        LocalStore::open_existing_device_space,
        LocalStore::open_read_only,
    ] {
        let store = open(&path)?;
        assert_eq!(
            store.read_record("local")?.unwrap().payload.content,
            record.payload.content
        );
        assert_eq!(store.memory_revision()?, revision);
        assert!(store.outgoing()?.is_empty());
        assert!(store.witness_verify()?.intact);
        assert_eq!(
            store
                .connection
                .query_row("PRAGMA journal_mode", [], |r| r.get::<_, String>(0))?,
            "wal"
        );
    }
    assert!(LocalStore::create_preview(&path).is_err());
    Connection::open(&path)?.execute_batch("DELETE FROM meta")?;
    assert!(LocalStore::open_existing(&path).is_err());
    assert!(!fs::read_dir(dir.path())?.any(|f| f
        .unwrap()
        .file_name()
        .to_string_lossy()
        .contains("bak-pre-")));
    Ok(())
}

#[test]
fn explicit_preview_refuses_prior_use_and_never_upgrades_legacy() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("prior.db");
    for suffix in ["-wal", "-shm", "-journal"] {
        let sidecar = dir.path().join(format!("prior.db{suffix}"));
        fs::write(&sidecar, "prior")?;
        assert!(LocalStore::create_preview(&path).is_err());
        assert!(!path.exists());
        assert_eq!(fs::read_to_string(&sidecar)?, "prior");
        fs::remove_file(sidecar)?;
    }
    for raw in [
        vec![],
        b"malformed".to_vec(),
        super::super::startup_schema_tests::golden_db()?,
    ] {
        fs::write(&path, &raw)?;
        assert!(LocalStore::create_preview(&path).is_err());
        assert!(LocalStore::open_preview(&path).is_err());
        assert_eq!(fs::read(&path)?, raw);
    }
    fs::remove_file(&path)?;
    drop(LocalStore::open(&path)?);
    for version in [1, 0, 2, 3] {
        Connection::open(&path)?.pragma_update(None, "user_version", version)?;
        let before = fs::read(&path)?;
        assert!(LocalStore::open_preview(&path).is_err());
        assert!(LocalStore::create_preview(&path).is_err());
        assert_eq!(fs::read(&path)?, before);
        assert!(!dir.path().join("prior.db-wal").exists());
        assert!(!dir.path().join("prior.db-shm").exists());
    }
    Ok(())
}
