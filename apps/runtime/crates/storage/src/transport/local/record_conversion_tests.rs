#![cfg(test)]

use super::*;
use rusqlite::{Connection, TransactionBehavior};
use serde_json::json;

fn v0() -> Result<Connection> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("legacy.db");
    std::fs::write(
        &path,
        include_bytes!("../../../../../../../test-cases/fixtures/db/respire-1x-synthetic.db"),
    )?;
    let source = Connection::open(path)?;
    let mut db = Connection::open_in_memory()?;
    rusqlite::backup::Backup::new(&source, &mut db)?.step(-1)?;
    super::super::witness::register_witness_functions(&db)?;
    Ok(db)
}

fn fixture(version: i32) -> Result<(Connection, SessionKeys)> {
    let db = if version == 0 {
        v0()?
    } else {
        let db = Connection::open_in_memory()?;
        schema::migrate(&db)?;
        db.pragma_update(None, "user_version", version)?;
        db
    };
    let keys = SessionKeys::from_urk([7; 32])?;
    let old = SessionKeys::from_legacy_urk([7; 32])?;
    for (id, deleted, writer) in [("a", 0, &old), ("b", 1, &keys), ("c", 0, &keys)] {
        let raw = json!({
            "kind":" Future ","tags":"a, b,,a", "title":"entry", "content":"\u{96ea}".repeat(501)+id,
            "user":"inner","updated_at":"clock","computer":"","project":"","created_at":"",
            "importance":"trivial","emotion":0.375,"supersedes":"old","superseded_by":"next",
            "see_also":["b","a","b"],"future":{"nullable":null,"empty":""},
            "memory_contract":1,"artifact":{"path":"fixture","future":{"key":null}}
        });
        let (nonce, cipher) = writer.encrypt_content(&raw.to_string())?;
        db.execute("INSERT INTO memories(id,user,updated_at,deleted,ciphertext,nonce,embedding_enc,embedding,
            dirty,recall_count,kind,tags,title,importance,content_head) VALUES
            (?1,'route','outer',?2,?3,?4,'opaque',x'1234',?2,17,' Future ','a, b,,a','entry','trivial','truncated')",
            rusqlite::params![id,deleted,cipher,nonce])?;
    }
    db.execute_batch("INSERT INTO memories(id,deleted,dirty) VALUES('d',1,0);
        CREATE TABLE observed AS SELECT id,user,updated_at,deleted,dirty,ciphertext,nonce,
            embedding_enc,embedding,recall_count FROM memories;
        CREATE TABLE edits(id TEXT);
        CREATE TRIGGER detect_edit AFTER UPDATE ON memories BEGIN INSERT INTO edits VALUES(new.id); END;")?;
    Ok((db, keys))
}

#[test]
fn full_diary_deleted_body_and_empty_tombstone() -> Result<()> {
    for version in [0, 1] {
        let (mut db, keys) = fixture(version)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        assert_eq!(convert(&tx, &keys)?, 4);
        assert!(tx.db_config(TRIGGERS)?);
        assert!(!tx.is_autocommit());
        tx.commit()?;
        assert_eq!(
            db.query_row("PRAGMA user_version", [], |r| r.get::<_, i32>(0))?,
            version
        );
        assert!(!db.prepare("SELECT * FROM observed EXCEPT SELECT id,user,updated_at,deleted,dirty,ciphertext,nonce,
            embedding_enc,embedding,recall_count FROM memories")?.exists([])?);
        assert!(!db.prepare("SELECT 1 FROM edits")?.exists([])?);
        for id in ["a", "b", "c"] {
            let row = structured_record::read(&db, id)?.unwrap();
            assert_eq!(row.deleted, id == "b");
            assert_eq!(row.payload.content, "\u{96ea}".repeat(501) + id);
            assert_eq!(row.payload.user, "inner");
            assert_eq!(row.payload.updated_at, "clock");
            assert_eq!(row.payload.kind, " Future ");
            assert_eq!(row.payload.importance, "trivial");
            assert_eq!(row.payload.see_also, ["b", "a", "b"]);
            assert_eq!(
                row.payload.unknown_fields["future"],
                json!({"nullable":null,"empty":""})
            );
            assert!(db
                .prepare(
                    "SELECT 1 FROM memories WHERE id=?1 AND length(content_head)=500
            AND json_type(artifact,'$.future.key')='null' AND json_type(artifact,'$.repo') IS NULL"
                )?
                .exists([id])?);
        }
        assert!(structured_record::read(&db, "d")?.is_none());
        db.execute("UPDATE memories SET recall_count=18 WHERE id='a'", [])?;
        assert!(db.prepare("SELECT 1 FROM edits WHERE id='a'")?.exists([])?);
    }
    Ok(())
}

#[test]
fn middle_failure_reverts_schema_rows_and_caller_work() -> Result<()> {
    for mutation in [
        "ciphertext='broken'",
        "nonce=''",
        "title='conflict'",
        "deleted=0,ciphertext='',nonce=''",
        "summary='conflict'",
    ] {
        let (mut db, keys) = fixture(1)?;
        db.execute(
            "INSERT OR REPLACE INTO meta(key,value) VALUES('memory_metadata_v1_enabled','1')",
            [],
        )?;
        db.execute(&format!("UPDATE memories SET {mutation} WHERE id='b'"), [])?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch("CREATE TABLE caller_work(id TEXT)")?;
        assert!(convert(&tx, &keys).is_err());
        assert!(tx.db_config(TRIGGERS)?);
        assert!(tx
            .prepare("SELECT 1 FROM memories WHERE id='a' AND content IS NOT NULL")?
            .exists([])?);
        tx.rollback()?;
        assert!(!db
            .prepare("SELECT 1 FROM sqlite_schema WHERE name IN ('memory_entries','caller_work')")?
            .exists([])?);
        assert!(!db
            .prepare("SELECT 1 FROM pragma_table_info('memories') WHERE name='content'")?
            .exists([])?);
        assert!(db
            .prepare("SELECT 1 FROM memories WHERE id='a' AND content_head='truncated'")?
            .exists([])?);
    }
    Ok(())
}

#[test]
fn rejects_ambiguous_json_and_temporary_triggers() -> Result<()> {
    let (mut db, keys) = fixture(1)?;
    let tx = db.transaction()?;
    let raw = r#"{"kind":"context","tags":"","title":"","content":"",
        "user":"","computer":"","project":"","created_at":"","updated_at":"","future":{"k":1,"k":null}}"#;
    assert!(decode(&tx, raw).is_err());
    tx.execute_batch("CREATE TEMP TRIGGER leak AFTER UPDATE ON memories BEGIN INSERT INTO edits VALUES(new.id); END;")?;
    assert!(convert(&tx, &keys).is_err());
    assert!(tx.db_config(TRIGGERS)?);
    Ok(())
}

fn review_fixture() -> Result<(Connection, SessionKeys, Value)> {
    let (db, keys) = fixture(1)?;
    db.execute_batch(
        "ALTER TABLE memories ADD COLUMN superseded_by TEXT;
        UPDATE memories SET superseded_by='next' WHERE deleted=0 OR id='b';
        INSERT OR REPLACE INTO meta(key,value) VALUES('memory_metadata_v1_enabled','1');",
    )?;
    let (cipher, nonce): (String, String) = db.query_row(
        "SELECT ciphertext,nonce FROM memories WHERE id='b'",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let mut raw: Value = serde_json::from_str(&keys.decrypt_content(&cipher, &nonce)?)?;
    raw["verification"] = json!({
        "record_revision":"rev","claim":"claim","scope":{"project":null,"future":false},
        "evidence":[{"kind":"memory","id":"ref","revision":"rev","future":[true,1]}],
        "method":"manual","confirmed_at":"then",
        "confirmed_by":{"kind":"human","id":"actor","event_id":"event","future":{}}
    });
    raw["source_refs"] = json!([{"id":"ref","revision":"rev","required":false,"future":[null,""]}]);
    let (nonce, cipher) = keys.encrypt_content(&raw.to_string())?;
    db.execute("UPDATE memories SET nonce=?1,ciphertext=?2,memory_contract=1,artifact=?3,verification=?4,source_refs=?5 WHERE id='b'",
        rusqlite::params![nonce,cipher,raw["artifact"].to_string(),raw["verification"].to_string(),raw["source_refs"].to_string()])?;
    Ok((db, keys, raw))
}

#[test]
fn duplicate_projection_keys_roll_back_middle_row() -> Result<()> {
    for (column, key) in [
        ("source_refs", "future"),
        ("artifact", "key"),
        ("verification", "future"),
    ] {
        let (mut db, keys, raw) = review_fixture()?;
        let ambiguous = raw[column].to_string().replacen(
            &format!(r#""{key}":"#),
            &format!(r#""{key}":42,"{key}":"#),
            1,
        );
        assert_ne!(ambiguous, raw[column].to_string());
        assert_eq!(serde_json::from_str::<Value>(&ambiguous)?, raw[column]);
        db.execute(
            &format!("UPDATE memories SET {column}=?1 WHERE id='b'"),
            [&ambiguous],
        )?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        assert!(
            convert(&tx, &keys).is_err(),
            "accepted duplicate in {column}"
        );
        assert!(tx.db_config(TRIGGERS)?);
        assert!(tx
            .prepare("SELECT 1 FROM memories WHERE id='a' AND content IS NOT NULL")?
            .exists([])?);
        tx.rollback()?;
        assert!(!db
            .prepare("SELECT 1 FROM pragma_table_info('memories') WHERE name='content'")?
            .exists([])?);
        assert!(db
            .prepare("SELECT 1 FROM memories WHERE id='a' AND content_head='truncated'")?
            .exists([])?);
        assert!(db
            .prepare(&format!(
                "SELECT 1 FROM memories WHERE id='b' AND {column}=?1"
            ))?
            .exists([ambiguous])?);
    }
    Ok(())
}

#[test]
fn nested_review_and_historical_relationship() -> Result<()> {
    let (mut db, keys, raw) = review_fixture()?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    assert_eq!(convert(&tx, &keys)?, 4);
    for field in ["artifact", "verification", "source_refs"] {
        let stored: String = tx.query_row(
            &format!("SELECT {field} FROM memories WHERE id='b'"),
            [],
            |r| r.get(0),
        )?;
        assert_eq!(serde_json::from_str::<Value>(&stored)?, raw[field]);
    }
    tx.rollback()?;
    db.execute(
        "UPDATE memories SET superseded_by='conflict' WHERE id='b'",
        [],
    )?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    assert!(convert(&tx, &keys).is_err());
    Ok(())
}

/// Run after #364 replay.generate in CARGO_TARGET_DIR/oracle. Use disposable
/// copies so stock SQLite can inspect committed heads independently.
#[test]
#[ignore = "requires the frozen #364 synthetic writer output"]
fn frozen_heads() -> Result<()> {
    let root = std::path::PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("oracle");
    let source = Connection::open_with_flags(
        root.join("source.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    for version in [0, 1] {
        let mut db = if version == 0 {
            let db = v0()?;
            let mut query = source.prepare("SELECT * FROM memories")?;
            let sql = format!(
                "INSERT INTO memories ({}) VALUES ({})",
                query.column_names().join(","),
                vec!["?"; query.column_count()].join(",")
            );
            let mut rows = query.query([])?;
            while let Some(row) = rows.next()? {
                let values = (0..row.as_ref().column_count())
                    .map(|i| row.get::<_, rusqlite::types::Value>(i))
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                db.execute(&sql, rusqlite::params_from_iter(values))?;
            }
            db.backup(rusqlite::DatabaseName::Main, root.join("source-0.db"), None)?;
            db
        } else {
            let mut db = Connection::open_in_memory()?;
            rusqlite::backup::Backup::new(&source, &mut db)?.step(-1)?;
            db
        };
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        assert_eq!(convert(&tx, &SessionKeys::from_urk([42; 32])?)?, 4);
        tx.commit()?;
        db.backup(
            rusqlite::DatabaseName::Main,
            root.join(format!("converted-{version}.db")),
            None,
        )?;
    }
    Ok(())
}
