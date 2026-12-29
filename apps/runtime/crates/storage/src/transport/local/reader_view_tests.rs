use super::*;

fn prepare(db: &mut Connection) -> Result<()> {
    let tx = db.transaction()?;
    add_structured_columns(&tx)?;
    add_memory_entries_view(&tx)?;
    tx.commit()?;
    Ok(())
}

#[test]
fn stock_read_only_wal_reader_sees_full_active_rows_and_committed_deletions() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("reader.db");
    let mut db = Connection::open(&path)?;
    db.execute_batch("PRAGMA journal_mode=WAL;")?;
    migrate(&db)?;
    prepare(&mut db)?;
    let content = format!("{}{}", "x".repeat(700), "\u{1f331}");
    db.execute("INSERT INTO memories(id,title,content,kind,tags,project,importance,parent_id,created_at,updated_at)
        VALUES ('active','title',?1,'context','z,a','project','important','parent','created','updated')", [&content])?;
    db.execute_batch("INSERT INTO memories(id,content,deleted) VALUES ('deleted','hidden',1);
        INSERT INTO memories(id,deleted) VALUES ('bodyless',0);")?;
    let reader = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut query = reader.prepare("SELECT * FROM memory_entries")?;
    assert_eq!(query.column_names(), vec!["id","title","content","kind","tags","project",
        "importance","parent_id","created_at","updated_at"]);
    let rows = query.query_map([], |row| (0..10).map(|i| row.get::<_, String>(i)).collect::<rusqlite::Result<Vec<_>>>())?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    assert_eq!(rows, vec![vec!["active".into(),"title".into(),content,"context".into(),"z,a".into(),
        "project".into(),"important".into(),"parent".into(),"created".into(),"updated".into()]]);
    drop(query);
    assert!(reader.execute("DELETE FROM memory_entries", []).is_err());
    db.execute("UPDATE memories SET deleted=1 WHERE id='active'", [])?;
    assert_eq!(reader.query_row("SELECT count(*) FROM memory_entries", [], |row| row.get::<_, i64>(0))?, 0);
    for _ in 0..2 {
        prepare(&mut db)?;
        let reopened = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        assert_eq!(reopened.query_row("SELECT count(*) FROM memory_entries", [], |row| row.get::<_, i64>(0))?, 0);
    }
    Ok(())
}

#[test]
fn incompatible_view_is_preserved_and_partial_columns_roll_back() -> Result<()> {
    let mut db = Connection::open_in_memory()?;
    migrate(&db)?;
    db.execute_batch("CREATE VIEW memory_entries AS SELECT id FROM memories;")?;
    assert!(prepare(&mut db).is_err());
    assert!(!db.prepare("SELECT 1 FROM pragma_table_info('memories') WHERE name='content'")?.exists([])?);
    assert_eq!(db.query_row("SELECT sql FROM sqlite_schema WHERE name='memory_entries'", [], |row| row.get::<_, String>(0))?,
        "CREATE VIEW memory_entries AS SELECT id FROM memories");
    Ok(())
}
