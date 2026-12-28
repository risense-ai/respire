use super::*;

fn install(db: &mut Connection) -> Result<()> {
    let tx = db.transaction()?;
    add_structured_columns(&tx)?;
    tx.commit()?;
    Ok(())
}

#[test]
fn conflicting_view_rolls_back_installation() -> Result<()> {
    let mut db = Connection::open_in_memory()?;
    migrate(&db)?;
    db.execute_batch("CREATE VIEW memory_entries AS SELECT id FROM memories")?;
    let original = catalog(&db)?;
    let result = install(&mut db);
    assert!(result.is_err_and(|err| err.to_string().contains("incompatible memory_entries")));
    assert_eq!(catalog(&db)?, original);
    Ok(())
}

#[test]
fn external_reader_sees_only_committed_active_bodies_in_wal() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("library.db");
    let mut store = LocalStore::open(&path)?;
    let db = &mut store.connection;
    db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")?;
    install(db)?;
    db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
    let open = || Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY);
    let reader = open()?;
    let body = format!("{}🌿", "x".repeat(501));
    let tx = db.transaction()?;
    tx.execute(
        "INSERT INTO memories (id, content, title, dirty) VALUES ('active', ?1, 'leaf', 0)",
        [&body],
    )?;
    tx.execute_batch("INSERT INTO memories (id, dirty) VALUES ('undecoded', 0)")?;
    assert!(!reader.prepare("SELECT 1 FROM memory_entries")?.exists([])?);
    tx.commit()?;
    assert!(dir.path().join("library.db-wal").metadata()?.len() > 0);
    {
        let mut query = reader.prepare("SELECT * FROM memory_entries")?;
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
        let rows = query.query_map([], |row| row.get::<_, String>("content"))?;
        assert_eq!(rows.collect::<rusqlite::Result<Vec<_>>>()?, [body]);
    }
    drop(reader);
    db.execute("UPDATE memories SET deleted=1 WHERE id='active'", [])?;
    assert!(!open()?
        .prepare("SELECT 1 FROM memory_entries")?
        .exists([])?);
    Ok(())
}

// Table SQL includes defaults. Include implicit indexes and every trigger too.
fn catalog(db: &Connection) -> Result<Vec<(String, String, Option<String>)>> {
    let mut statement = db.prepare("SELECT type,name,sql FROM sqlite_schema ORDER BY type,name")?;
    let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

#[test]
fn fresh_store_preserves_defaults_and_distinct_values_across_two_reopens() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("structured.db");
    let expected = {
        let mut store = LocalStore::open(&path)?;
        let db = &mut store.connection;
        assert!(!db
            .prepare("SELECT 1 FROM pragma_table_info('memories') WHERE name='content'")?
            .exists([])?);
        install(db)?;
        db.execute_batch(
            r#"INSERT INTO memories(id,dirty,deleted) VALUES ('absent',0,1);
               INSERT INTO memories(id,dirty,content,payload_user,payload_updated_at,emotion,see_also,extensions)
               VALUES ('empty',0,'','','',0,'["z","a","z"]','{"n":null,"s":"","a":[]}');"#,
        )?;
        catalog(db)?
    };
    for _ in 0..2 {
        let db = &mut Connection::open(&path)?;
        assert_eq!(catalog(db)?, expected);
        install(db)?;
        assert_eq!(catalog(db)?, expected);
        assert!(db.query_row(
            "SELECT content IS NULL AND payload_user IS NULL AND payload_updated_at IS NULL
                AND emotion=-1 AND supersedes='' AND superseded_by='' AND see_also='[]'
                AND extensions='{}' AND json_type(extensions,'$.n') IS NULL
             FROM memories WHERE id='absent'",
            [],
            |row| row.get::<_, bool>(0),
        )?);
        assert!(db.query_row(
            r#"SELECT content='' AND payload_user='' AND payload_updated_at='' AND emotion=0
                AND see_also='["z","a","z"]' AND json_type(extensions,'$.n')='null'
                AND json_extract(extensions,'$.s')='' AND json_extract(extensions,'$.a')='[]'
             FROM memories WHERE id='empty'"#,
            [],
            |row| row.get::<_, bool>(0),
        )?);
    }
    Ok(())
}

#[test]
fn incompatible_historical_link_rolls_back_partial_ddl() -> Result<()> {
    let mut db = Connection::open_in_memory()?;
    migrate(&db)?;
    db.execute_batch("ALTER TABLE memories ADD COLUMN superseded_by BLOB;")?;
    let original = catalog(&db)?;
    let error = install(&mut db).unwrap_err();
    assert!(error.to_string().contains("memories.superseded_by"));
    assert_eq!(catalog(&db)?, original);
    Ok(())
}

#[test]
fn incompatible_body_or_emotion_default_blocks_installation() -> Result<()> {
    for declaration in ["content TEXT NOT NULL DEFAULT ''", "emotion REAL DEFAULT 0"] {
        let mut db = Connection::open_in_memory()?;
        migrate(&db)?;
        db.execute_batch(&format!("ALTER TABLE memories ADD COLUMN {declaration}"))?;
        let original = catalog(&db)?;
        assert!(install(&mut db).is_err());
        assert_eq!(catalog(&db)?, original);
    }
    Ok(())
}

#[test]
fn historical_link_and_pending_evidence_survive_additions() -> Result<()> {
    let mut db = Connection::open_in_memory()?;
    migrate(&db)?;
    db.execute_batch("ALTER TABLE memories ADD COLUMN superseded_by TEXT;")?;
    migrate(&db)?;
    db.execute_batch(include_str!("sync_schema.sql"))?;
    db.execute_batch(
        "INSERT INTO memories(id,user,updated_at,ciphertext,nonce,embedding_enc,superseded_by)
         VALUES ('legacy','outer','wire','sealed','iv','vector','next');
         CREATE TEMP TABLE original AS SELECT * FROM sync_outbox;",
    )?;
    assert!(db
        .prepare("SELECT 1 FROM original WHERE id='legacy'")?
        .exists([])?);
    install(&mut db)?;
    assert!(db.query_row(
        "SELECT user='outer' AND updated_at='wire' AND ciphertext='sealed' AND nonce='iv'
            AND embedding_enc='vector' AND superseded_by='next' AND dirty=1 AND content IS NULL
         FROM memories WHERE id='legacy'",
        [],
        |row| row.get::<_, bool>(0),
    )?);
    assert!(!db
        .prepare("SELECT * FROM original EXCEPT SELECT * FROM sync_outbox")?
        .exists([])?);
    assert!(!db
        .prepare("SELECT * FROM sync_outbox EXCEPT SELECT * FROM original")?
        .exists([])?);
    Ok(())
}
