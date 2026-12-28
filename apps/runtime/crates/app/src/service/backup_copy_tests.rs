#![cfg(test)]

use super::{backup_database, backup_database_policy, sanitize_detached_backup};
use crate::transport::local::{LocalStore, StoreScope};
use rusqlite::{params, Connection};
use std::{fs, path::Path};

const GRANT: &[u8] = b"synthetic-no-authority-grant-page-marker";
const HISTORIC: &[u8] = b"synthetic-no-authority-retired-grant-page";

fn contains(bytes: &[u8], expected: &[u8]) -> bool {
    bytes.windows(expected.len()).any(|window| window == expected)
}

#[test]
fn copy_lanes_keep_same_sqlite_state_but_only_rollback_retains_grants() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let source = root.path().join("fixture.db");
    let portable = root.path().join("portable.db");
    let rollback = root.path().join("rollback.db");
    let connection = Connection::open(&source)?;
    connection.execute_batch(
        "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;
         PRAGMA secure_delete=OFF; PRAGMA user_version=7;
         CREATE TABLE memories(id INTEGER PRIMARY KEY, payload TEXT);
         CREATE TABLE access_grants(id INTEGER PRIMARY KEY, token BLOB);",
    )?;
    connection.execute("INSERT INTO memories VALUES(1,'committed fixture')", [])?;
    connection.execute("INSERT INTO access_grants VALUES(1,?1)", params![GRANT])?;
    connection.execute("INSERT INTO access_grants VALUES(2,?1)", params![HISTORIC])?;
    connection.execute("DELETE FROM access_grants WHERE id=2", [])?;

    backup_database_policy(&source, &portable, true)?;
    backup_database_policy(&source, &rollback, false)?;
    for image in [&portable, &rollback] {
        let detached = Connection::open(image)?;
        let row: String = detached.query_row("SELECT payload FROM memories", [], |r| r.get(0))?;
        let version: i64 = detached.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        assert_eq!(row, "committed fixture");
        assert_eq!(version, 7);
    }
    let exported = fs::read(&portable)?;
    assert!(!contains(&exported, GRANT));
    assert!(!contains(&exported, HISTORIC));
    assert!(contains(&fs::read(&rollback)?, GRANT));
    let original: Vec<u8> =
        connection.query_row("SELECT token FROM access_grants", [], |row| row.get(0))?;
    assert_eq!(original, GRANT);
    Ok(())
}

#[test]
fn refuses_a_backup_if_grant_removal_alters_other_rows() -> anyhow::Result<()> {
    let mut backup = Connection::open_in_memory()?;
    backup.execute_batch(
        "CREATE TABLE memories(id INTEGER PRIMARY KEY, payload TEXT);
         CREATE TABLE access_grants(id INTEGER PRIMARY KEY, token BLOB);
         INSERT INTO memories VALUES(1,'source');
         INSERT INTO access_grants VALUES(1,x'00');
         CREATE TRIGGER unrelated AFTER DELETE ON access_grants BEGIN
             UPDATE memories SET payload='changed' WHERE id=1;
         END;",
    )?;
    assert!(sanitize_detached_backup(&mut backup).is_err());
    let original: String = backup.query_row("SELECT payload FROM memories", [], |r| r.get(0))?;
    let grants: i64 = backup.query_row("SELECT count(*) FROM access_grants", [], |r| r.get(0))?;
    assert_eq!(original, "source");
    assert_eq!(grants, 1);
    Ok(())
}

#[test]
fn leaves_a_legacy_database_without_a_grant_schema_compatible() -> anyhow::Result<()> {
    let mut backup = Connection::open_in_memory()?;
    backup.execute_batch("PRAGMA user_version=3; CREATE TABLE memories(id INTEGER PRIMARY KEY);")?;
    sanitize_detached_backup(&mut backup)?;
    let version: i64 = backup.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    assert_eq!(version, 3);
    assert!(!backup
        .prepare("SELECT 1 FROM sqlite_master WHERE name='access_grants'")?
        .exists([])?);
    Ok(())
}

fn seed_cascade(backup: &Connection) -> anyhow::Result<()> {
    let foreign_keys: i64 = backup.query_row("PRAGMA foreign_keys", [], |r| r.get(0))?;
    assert_eq!(foreign_keys, 1, "Runtime's locked SQLite must enable foreign keys");
    backup.execute_batch(
        "CREATE TABLE access_grants(id INTEGER PRIMARY KEY);
         CREATE TABLE dependent(id INTEGER PRIMARY KEY,
             grant_id INTEGER REFERENCES access_grants(id) ON DELETE CASCADE);
         INSERT INTO access_grants VALUES(11);
         INSERT INTO dependent VALUES(22,11);",
    )?;
    Ok(())
}

#[test]
fn cascade_into_other_rows_is_rejected_and_rolled_back() -> anyhow::Result<()> {
    let mut backup = Connection::open_in_memory()?;
    seed_cascade(&backup)?;
    let error = sanitize_detached_backup(&mut backup).unwrap_err();
    assert_eq!(error.to_string(), "snapshot grant removal changed unrelated rows");
    let rows: (i64, i64) = backup.query_row(
        "SELECT d.id,g.id FROM dependent d JOIN access_grants g ON g.id=d.grant_id",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    assert_eq!(rows, (22, 11));
    Ok(())
}

#[test]
fn failed_portable_export_removes_only_its_new_destination() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let source = root.path().join("source.db");
    let destination = root.path().join("portable.db");
    let existing = root.path().join("existing.db");
    seed_cascade(&Connection::open(&source)?)?;
    let source_bytes = fs::read(&source)?;
    fs::write(&existing, b"preexisting fixture")?;

    let error = backup_database(&source, &destination).unwrap_err();
    assert_eq!(error.to_string(), "snapshot grant removal changed unrelated rows");
    assert_eq!(
        fs::symlink_metadata(&destination).unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
    assert!(backup_database(&source, &existing).is_err());
    assert!(backup_database(&source, &source).is_err());
    assert_eq!(fs::read(&existing)?, b"preexisting fixture");
    assert_eq!(fs::read(&source)?, source_bytes);
    assert_eq!(fs::read_dir(root.path())?.count(), 2);
    Ok(())
}

#[test]
fn subtree_preorder_breaks_cycles() {
    let members = std::collections::HashSet::from(["a".to_owned(), "b".to_owned(), "c".to_owned()]);
    let children_of = std::collections::HashMap::from([("a", vec!["b", "c"]), ("b", vec!["a"])]);
    assert_eq!(super::subtree_preorder("a", &members, &children_of), vec!["a", "b", "c"]);
}

fn profile_fixture(
    path: &Path,
    destination: Option<&str>,
) -> anyhow::Result<(LocalStore, StoreScope)> {
    let store = LocalStore::create_preview(path)?;
    let root = path.parent().unwrap().canonicalize()?;
    let scope = StoreScope {
        installation: root.clone(),
        profile: root,
        database: path.canonicalize()?,
        generation: uuid::Uuid::new_v4().to_string(),
        space: "fixture".into(),
        owner: "synthetic-owner".into(),
    };
    store.install_store_scope(&scope, destination)?;
    Ok((store, scope))
}

#[test]
fn preview_portable_wal_and_offline_import() -> anyhow::Result<()> {
    let _isolate = crate::test_lock::Isolate::new()?;
    let _deferred = respire_core_sdk::defer_indexing();
    let root = super::data_dir();
    fs::create_dir_all(&root)?;
    let source = root.join("rsrs.db");
    let destination = "synthetic-cloud-destination";
    let (store, scope) = profile_fixture(&source, Some(destination))?;
    let writer = Connection::open(&source)?;
    writer.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
    let before = fs::read(&source)?;
    let content = "Unicode \u{1f331} long row\n".repeat(1024);
    let input = serde_json::json!([{
        "id":"original", "content":content, "title":"Preview", "kind":"context",
        "tags":["one","two"], "project":"demo", "importance":"important",
        "created_at":"2026-01-01T00:00:00Z", "updated_at":"2026-01-02T00:00:00Z"
    }]);
    assert_eq!(super::import_json_text(&input.to_string())?.imported, 1);
    writer.execute_batch("INSERT INTO access_grants SELECT 'grant','reader',id,'synthetic-grant-hash','today',0 FROM memory_entries")?;
    assert_eq!(fs::read(&source)?, before);
    assert!(fs::metadata(root.join("rsrs.db-wal"))?.len() > 32);
    let operation = |db: &Connection| {
        db.query_row("SELECT op_id, state, local_payload FROM sync_outbox", [], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, rusqlite::types::Value>(2)?,
            ))
        })
    };
    let pending = operation(&writer)?;
    assert_eq!(pending.1, "unsealed");
    let portable = root.join("portable.db");
    writer.execute_batch(
        "BEGIN IMMEDIATE; INSERT INTO meta VALUES('in_flight','uncommitted-marker')",
    )?;
    super::backup_db(&portable)?;
    writer.execute_batch("ROLLBACK")?;
    let bytes = fs::read(&portable)?;
    assert!(super::backup_db(&portable).is_err());
    assert!(super::backup_db(&source).is_err());
    assert!(!contains(&bytes, b"uncommitted-marker"));
    assert!(!contains(&bytes, b"synthetic-grant-hash"));
    assert!(!contains(&bytes, destination.as_bytes()));
    assert!(!contains(&bytes, scope.generation.as_bytes()));
    let rollback = root.join("rollback.db");
    backup_database_policy(&source, &rollback, false)?;
    let recovery = fs::read(&rollback)?;
    assert!(contains(&recovery, scope.generation.as_bytes()));
    let grant_sql = "SELECT id,label,root_id,token_hash,created_at,revoked FROM access_grants";
    let grant = |db: &Connection| {
        db.query_row(grant_sql, [], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, i64>(5)?,
            ))
        })
    };
    let original = grant(&writer)?;
    assert_eq!(grant(&Connection::open(&rollback)?)?, original);
    let offline = root.join("offline");
    assert!(super::restore_portable_offline(&rollback, &offline).is_err());
    assert!(!offline.exists());
    let restored = super::restore_portable_offline(&portable, &offline)?;
    assert!(super::restore_portable_offline(&portable, &offline).is_err());
    assert_eq!(fs::read(&restored)?, bytes);
    assert_eq!(fs::read_dir(&offline)?.count(), 1);
    let expected = read_agent(&source)?;
    assert_eq!(expected[2], content);
    assert_eq!(expected[0], original.2);
    assert_eq!(read_agent(&portable)?, expected);
    assert_eq!(read_agent(&restored)?, expected);
    let detached_db = Connection::open_with_flags(&restored, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    assert_eq!(operation(&detached_db)?, pending);
    let detached = LocalStore::open_read_only(&restored)?;
    assert!(detached.verified_store_owner(&scope).is_err());
    let entries = super::export_json_from_store(&detached)?;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].content, content);
    let json = root.join("export.json");
    assert_eq!(super::export_json(&json)?, 1);
    let exported: serde_json::Value = serde_json::from_slice(&fs::read(&json)?)?;
    assert_eq!(serde_json::to_value(&entries)?, exported);
    let imported = tempfile::tempdir()?;
    let target = imported.path().join("rsrs.db");
    let (device, local) = profile_fixture(&target, None)?;
    std::env::set_var("RSRS_DATA_DIR", imported.path());
    assert_eq!(super::import_json(&json)?.imported, 1);
    assert_eq!(super::import_json(&json)?.duplicates, 1);
    assert_eq!(read_agent(&target)?[1..], expected[1..]);
    assert!(!device.bound_to(&local, &local.owner, destination)?);
    let db = Connection::open(&target)?;
    assert!(!db.prepare("SELECT 1 FROM sync_outbox")?.exists([])?);
    assert!(!db.prepare("SELECT 1 FROM access_grants")?.exists([])?);
    assert!(store.bound_to(&scope, &scope.owner, destination)?);
    assert_eq!(grant(&writer)?, original);
    assert_eq!(operation(&writer)?, pending);
    assert_eq!(read_agent(&source)?, expected);
    assert_eq!(fs::read_dir(&offline)?.count(), 1);
    assert!(!offline.join("session.json").exists());
    assert_eq!(fs::read(&source)?, before);
    assert_eq!(fs::read(&rollback)?, recovery);
    assert_eq!(fs::read(&portable)?, bytes);
    assert!(device.forget_memory_exact(&read_agent(&target)?[0])?);
    let reopened =
        Connection::open_with_flags(&target, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    assert!(!reopened
        .prepare("SELECT 1 FROM memory_entries")?
        .exists([])?);
    Ok(())
}

fn read_agent(path: &Path) -> anyhow::Result<Vec<String>> {
    let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut query = db.prepare("SELECT * FROM memory_entries")?;
    assert_eq!(
        query.column_names(),
        [
            "id",
            "title",
            "content",
            "kind",
            "tags",
            "project",
            "importance",
            "parent_id",
            "created_at",
            "updated_at"
        ]
    );
    let mut rows = query.query([])?;
    let row = rows.next()?.unwrap();
    let result = (0..10)
        .map(|i| row.get(i))
        .collect::<rusqlite::Result<Vec<String>>>()?;
    assert!(rows.next()?.is_none());
    drop(rows);
    assert!(db.execute("DELETE FROM access_grants", []).is_err());
    Ok(result)
}

#[test]
fn portable_rejects_incomplete_generations_and_preserves_evidence() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let source = root.path().join("source.db");
    let dest = root.path().join("portable.db");
    let profile = root.path().join("offline");
    let sidecar = root.path().join("portable.db-wal");
    let (store, _) = profile_fixture(&source, None)?;
    fs::write(&sidecar, b"prior generation")?;
    assert!(crate::transport::local::export_portable(&source, &dest).is_err());
    assert!(!dest.exists());
    assert_eq!(fs::read(&sidecar)?, b"prior generation");
    fs::remove_file(&sidecar)?;
    crate::transport::local::export_portable(&source, &dest)?;
    fs::write(&sidecar, b"prior generation")?;
    assert!(super::restore_portable_offline(&dest, &profile).is_err());
    assert!(!profile.exists());
    fs::remove_file(sidecar)?;
    let image = fs::read(&dest)?;
    fs::write(&dest, &image[..image.len() / 2])?;
    assert!(super::restore_portable_offline(&dest, &profile).is_err());
    assert!(!profile.exists());
    drop(store);
    Ok(())
}
