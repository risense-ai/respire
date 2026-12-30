#![cfg(test)]

use super::*;
use crate::transport::MemoryTransport;

fn sample() -> Result<MemoryEntry> {
    let mut value = serde_json::json!({
        "id":"entry-1", "kind":"Context", "tags":["first", "comma,tag"],
        "title":"Complete local entry", "content":"", "user":"payload-author",
        "computer":"fixture-host", "project":"offline", "created_at":"2026-12-01T00:00:00Z",
        "updated_at":"2026-12-02T00:00:00Z", "emotion":0.25, "parent_id":"root",
        "importance":"important", "device":"fixture/windows", "modified_by":"fixture/linux",
        "supersedes":"prior", "superseded_by":"next", "see_also":["z", "a"],
        "memory_contract":1, "summary":"Summary", "source_refs":[],
        "artifact":{"path":"a", "purpose":"Fixture artifact"},
        "future":{"nested":[null,{"value":"kept"}]}, "nullable_extension":null
    });
    value["content"] = format!("{}\nsecond line\nunique-tail", "\u{8bb0}\u{5fc6}\u{1f680}".repeat(600)).into();
    Ok(serde_json::from_value(value)?)
}

#[test]
fn plaintext_permanent_clear_includes_rows_without_ciphertext() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let store = LocalStore::open_plaintext(&directory.path().join("working.db"))?;
    store.meta_set("memory_metadata_v1_enabled", "1")?;
    for (id, automatic) in [("explicit", false), ("expired", true)] {
        let mut entry = sample()?;
        entry.id = id.into();
        store.put_entry(&entry, "owner", &entry.updated_at, false, None, &[])?;
        if automatic {
            store.forget(id)?;
            store.connection.execute("UPDATE memories SET updated_at='2000-01-01T00:00:00Z' WHERE id=?1", [id])?;
            assert_eq!(store.auto_purge_old(1)?, 1);
            assert_eq!(store.auto_purge_old(1)?, 0);
        } else {
            assert!(store.purge_entry(id)?);
        }
        let remaining: (String, f64, String, String, String, String, String, String) = store.connection.query_row(
            "SELECT content,emotion,supersedes,superseded_by,see_also,extras,payload_user,payload_updated_at FROM memories WHERE id=?1",
            [id], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?,row.get(5)?,row.get(6)?,row.get(7)?)))?;
        assert_eq!(remaining, (String::new(), -1.0, String::new(), String::new(), "[]".into(), "{}".into(), String::new(), String::new()));
        assert!(store.entry(id)?.unwrap().0.content.is_empty());
        assert!(store.active_entry_records([id])?.is_empty());
    }
    let mut restored = sample()?;
    restored.id = "restored".into();
    store.put_entry(&restored, "owner", &restored.updated_at, true, None, &[])?;
    let writer = LocalStore::open_plaintext(&directory.path().join("working.db"))?;
    let (ready, written) = std::sync::mpsc::channel();
    let (release, proceed) = std::sync::mpsc::channel();
    let expected = restored.content.clone();
    let purged = std::thread::scope(|scope| -> Result<usize> {
    let restore = scope.spawn(move || -> Result<()> {
        writer.write_transaction(|| {
            let version = writer.entry_record("restored")?.unwrap().version;
            writer.put_entry(&restored, "owner", &restored.updated_at, false, Some(version), &[])?;
            ready.send(())?;
            proceed.recv_timeout(std::time::Duration::from_secs(5))?;
            Ok(())
        })
    });
    written.recv_timeout(std::time::Duration::from_secs(5))?;
    let unlock = scope.spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(100));
        release.send(())
    });
    let purged = store.auto_purge_old(1);
    unlock.join().unwrap()?;
    restore.join().unwrap()?;
    purged
    })?;
    assert_eq!(purged, 0);
    let record = store.entry_record("restored")?.unwrap();
    assert!(!record.memory.deleted);
    assert_eq!(record.entry.content, expected);

    let legacy = LocalStore::open(&directory.path().join("legacy.db"))?;
    for (id, ciphertext) in [("legacy-body", "original bytes"), ("legacy-empty", "")] {
        let mut memory = StoredMemory::new_pending(id.into(), "owner".into());
        memory.ciphertext = ciphertext.into();
        memory.local_title = "legacy projection".into();
        memory.local_tags = "[\"taxonomy\"]".into();
        memory.updated_at = "2000-01-01T00:00:00Z".into();
        memory.deleted = true;
        legacy.put(&memory)?;
    }
    assert_eq!(legacy.auto_purge_old(1)?, 1);
    assert_eq!(legacy.auto_purge_old(1)?, 0);
    let rows = legacy.all(true)?;
    assert!(rows.iter().find(|row| row.id == "legacy-body").unwrap().local_title.is_empty());
    assert_eq!(rows.iter().find(|row| row.id == "legacy-empty").unwrap().local_title, "legacy projection");
    assert_eq!(rows.iter().find(|row| row.id == "legacy-empty").unwrap().local_tags, "[\"taxonomy\"]");
    Ok(())
}

#[test]
fn complete_plaintext_roundtrip_is_readable_with_stock_sqlite() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("working.db");
    let entry = sample()?;
    let store = LocalStore::open_plaintext(&path)?;
    store.meta_set("memory_metadata_v1_enabled", "1")?;
    assert_eq!(store.put_entry(&entry, "storage-owner", "2026-12-03T00:00:00Z", false, None, &[])?, 1);
    let record = store.entry_record(&entry.id)?.unwrap();
    assert_eq!(record.version, 1);
    assert_eq!(record.memory.user, "storage-owner");
    assert_eq!(record.memory.updated_at, "2026-12-03T00:00:00Z");
    assert_eq!(record.memory.local_tags, entry.tags.join(","));
    assert_eq!(store.all(false)?[0].local_tags, entry.tags.join(","));
    assert_eq!(serde_json::from_str::<Vec<String>>(&store.connection.query_row::<String,_,_>(
        "SELECT tags FROM memories", [], |row| row.get(0))?)?, entry.tags);
    assert_eq!(serde_json::to_value(&record.entry)?, serde_json::to_value(&entry)?);
    let selected = store.active_entry_records([entry.id.as_str(), entry.id.as_str(), "missing"])?;
    assert_eq!(selected.len(), 1);
    let mut visits = 0;
    store.visit_active_entry_records([entry.id.as_str(), entry.id.as_str(), "missing"], |record| {
        record?; visits += 1; Ok(())
    })?;
    assert_eq!(visits, 1);
    assert_eq!(serde_json::to_value(&selected[0].entry)?, serde_json::to_value(&entry)?);
    assert!(store.active_entry_records(std::iter::empty::<&str>())?.is_empty());
    assert_eq!(store.entry_records(false)?.len(), 1);
    assert_eq!(serde_json::to_value(store.entry(&entry.id)?.unwrap().0)?, serde_json::to_value(&entry)?);
    store.connection.execute_batch("DROP INDEX retrieval_changes_revision")?;
    drop(store);
    let db = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let actual: (String, String, String, String, String, String) = db.query_row(
        "SELECT content,user,payload_user,updated_at,payload_updated_at,content_head FROM memories",
        [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?)))?;
    assert_eq!(actual, (entry.content.clone(), "storage-owner".into(), entry.user.clone(),
        "2026-12-03T00:00:00Z".into(),entry.updated_at.clone(),entry.content.chars().take(500).collect()));
    assert_eq!(db.query_row::<i64,_,_>("PRAGMA user_version", [], |r| r.get(0))?, 2);
    drop(db);
    let reopened = LocalStore::open_plaintext(&path)?;
    assert_eq!(reopened.connection.query_row::<i64, _, _>(
        "SELECT count(*) FROM sqlite_schema WHERE name='retrieval_changes_revision'", [], |row| row.get(0))?, 1);
    assert_eq!(serde_json::to_value(reopened.entry(&entry.id)?.unwrap().0)?, serde_json::to_value(entry)?);
    assert!(reopened.witness_verify()?.intact);
    Ok(())
}

#[test]
fn offline_edits_capture_immutable_versions_and_relationship_delete_changes() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let store = LocalStore::open_plaintext(&directory.path().join("working.db"))?;
    store.meta_set("memory_metadata_v1_enabled", "1")?;
    let mut entry = sample()?;
    store.connection.execute("INSERT INTO sync_base(id,rev) VALUES(?1,7)", [&entry.id])?;
    for expected in [None, Some(1), Some(2)] {
        entry.content.push_str("\ntail edit");
        store.put_entry(&entry, "owner", "2026-12-03T00:00:00Z", false, expected, &[])?;
    }
    let snapshots = store.connection.prepare("SELECT op_id,parent_op_id,local_version,entry,extras FROM sync_outbox ORDER BY seq")?
        .query_map([], |r| Ok((r.get::<_,String>(0)?,r.get::<_,Option<String>>(1)?,r.get::<_,i64>(2)?,r.get::<_,String>(3)?,r.get::<_,String>(4)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    assert_eq!(snapshots.len(), 3);
    assert_eq!(store.connection.query_row::<i64,_,_>("SELECT count(*) FROM sync_outbox WHERE base_rev=7", [], |r| r.get(0))?, 3);
    assert_eq!(snapshots[0].1, None);
    for i in 0..3 {
        assert_eq!(snapshots[i].2, i as i64 + 1);
        if i > 0 { assert_eq!(snapshots[i].1.as_deref(), Some(snapshots[i-1].0.as_str())); }
        let snapshot: serde_json::Value = serde_json::from_str(&snapshots[i].3)?;
        assert_eq!(snapshot["content"], format!("{}{}", sample()?.content, "\ntail edit".repeat(i+1)));
        assert_eq!(snapshot["see_also"], serde_json::json!(["z", "a"]));
        assert_eq!(serde_json::from_str::<serde_json::Value>(&snapshots[i].4)?["nullable_extension"], serde_json::Value::Null);
    }
    let revision = store.memory_revision()?;
    store.entry(&entry.id)?;
    store.count()?;
    store.bump_recall_count(&entry.id)?;
    assert_eq!(store.memory_revision()?, revision);
    assert_eq!(store.entry(&entry.id)?.unwrap().1, 3);
    assert!(store.set_parent(&entry.id, "new-root")?);
    assert_eq!(store.entry(&entry.id)?.unwrap().1, 4);
    assert!(store.forget(&entry.id)?);
    assert_eq!(store.entry(&entry.id)?.unwrap().1, 5);
    assert_eq!(store.connection.query_row::<i64,_,_>("SELECT count(*) FROM sync_outbox", [], |r| r.get(0))?, 5);
    assert!(store.witness_verify()?.intact);
    assert_eq!(store.connection.query_row::<String,_,_>("SELECT entry FROM sync_outbox WHERE local_version=1", [], |r| r.get(0))?, snapshots[0].3);
    Ok(())
}

#[test]
fn queue_failure_and_stale_version_roll_back_every_write() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let store = LocalStore::open_plaintext(&directory.path().join("working.db"))?;
    store.meta_set("memory_metadata_v1_enabled", "1")?;
    let mut entry = sample()?;
    store.put_entry(&entry, "owner", &entry.updated_at, false, None, &[])?;
    let revision = store.memory_revision()?;
    let witness = store.witness_verify()?.head;
    store.connection.execute_batch("CREATE TRIGGER fail_queue BEFORE INSERT ON sync_outbox BEGIN SELECT RAISE(ABORT,'queue failure'); END;")?;
    entry.content.push_str("should roll back");
    let error = store.put_entry(&entry, "owner", &entry.updated_at, false, Some(1), &[]).unwrap_err();
    assert!(error.to_string().contains("queue failure"));
    assert_eq!(store.entry(&entry.id)?.unwrap().0.content, sample()?.content);
    assert_eq!(store.entry(&entry.id)?.unwrap().1, 1);
    assert_eq!(store.memory_revision()?, revision);
    assert_eq!(store.witness_verify()?.head, witness);
    assert!(store.forget(&entry.id).is_err());
    assert_eq!(store.entry(&entry.id)?.unwrap().1, 1);
    let mut new_entry = entry.clone();
    new_entry.id = "new-id".into();
    assert!(store.put_entry(&new_entry, "owner", &entry.updated_at, false, None, &[]).is_err());
    assert!(store.entry(&new_entry.id)?.is_none());
    assert_eq!(store.memory_revision()?, revision);
    assert_eq!(store.witness_verify()?.head, witness);
    store.connection.execute_batch("DROP TRIGGER fail_queue;")?;
    store.connection.execute("INSERT INTO core_artifacts(memory_id,model,source,artifact) VALUES(?1,'fixture','stale',x'01')", [&entry.id])?;
    store.connection.execute_batch("CREATE TRIGGER fail_artifact BEFORE DELETE ON core_artifacts BEGIN SELECT RAISE(ABORT,'artifact failure'); END;")?;
    store.write_transaction(|| {
        let error = store.put_entry(&entry, "owner", &entry.updated_at, false, Some(1), &[]).unwrap_err();
        assert!(error.to_string().contains("artifact failure"));
        assert_eq!(store.entry(&entry.id)?.unwrap().1, 1);
        assert_eq!(store.entry(&entry.id)?.unwrap().0.content, sample()?.content);
        assert_eq!(store.memory_revision()?, revision);
        assert_eq!(store.witness_verify()?.head, witness);
        Ok(())
    })?;
    store.connection.execute_batch("DROP TRIGGER fail_artifact;")?;
    assert!(store.put_entry(&entry, "owner", &entry.updated_at, false, Some(0), &[]).unwrap_err().is::<MemorySourceChanged>());
    assert_eq!(store.entry(&entry.id)?.unwrap().1, 1);
    Ok(())
}

#[test]
fn plaintext_open_refuses_legacy_without_mutating_rows_or_pending_operations() -> Result<()> {
    let directory = tempfile::tempdir()?;
    for version in [0, 1] {
        let path = directory.path().join(format!("legacy-{version}.db"));
        let store = LocalStore::open(&path)?;
        let mut memory = StoredMemory::new_pending("old-id".into(), "old-owner".into());
        memory.ciphertext = "original bytes".into();
        memory.nonce = "original nonce".into();
        memory.updated_at = "2026-12-01T00:00:00Z".into();
        store.put_inner(&memory, true)?;
        store.connection.pragma_update(None,"user_version",version)?;
        drop(store);
        let before = std::fs::read(&path)?;
        assert!(LocalStore::open_plaintext(&path).err().unwrap().to_string().contains("verified plaintext conversion"));
        assert!(LocalStore::open_existing_device_space(&path).err().unwrap().to_string().contains("verified plaintext conversion"));
        assert_eq!(std::fs::read(&path)?, before);
        let db = Connection::open(&path)?;
        assert_eq!(db.query_row::<String,_,_>("SELECT ciphertext FROM memories",[],|r|r.get(0))?,"original bytes");
        assert_eq!(db.query_row::<String,_,_>("SELECT nonce FROM sync_outbox",[],|r|r.get(0))?,"original nonce");
    }
    Ok(())
}

#[test]
fn unchanged_save_keeps_version_clean_state_revision_and_snapshot_count() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let store = LocalStore::open_plaintext(&directory.path().join("working.db"))?;
    store.meta_set("memory_metadata_v1_enabled", "1")?;
    let entry = sample()?;
    store.put_entry(&entry, "owner", &entry.updated_at, false, None, &[])?;
    store.connection.execute_batch("UPDATE memories SET dirty=0; UPDATE sync_outbox SET state='applied';")?;
    let revision = store.memory_revision()?;
    let witness = store.witness_verify()?.head;
    assert_eq!(store.put_entry(&entry, "owner", &entry.updated_at, false, Some(1), &[])?, 1);
    assert_eq!(store.memory_revision()?, revision);
    assert_eq!(store.witness_verify()?.head, witness);
    assert_eq!(store.connection.query_row::<i64,_,_>("SELECT dirty FROM memories", [], |r| r.get(0))?, 0);
    assert_eq!(store.connection.query_row::<i64,_,_>("SELECT count(*) FROM sync_outbox", [], |r| r.get(0))?, 1);
    Ok(())
}

#[test]
fn legacy_initializer_refuses_v2_and_initialized_connections_preserve_it() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("working.db");
    drop(LocalStore::open_plaintext(&path)?);
    let before = std::fs::read(&path)?;
    assert!(LocalStore::open(&path).err().unwrap().to_string().contains("explicit local writer"));
    for open in [LocalStore::open_existing, LocalStore::open_existing_device_space] {
        let store = open(&path)?;
        store.require_plaintext()?;
        assert_eq!(store.count()?, 0);
    }
    assert_eq!(LocalStore::open_read_only(&path)?.count()?, 0);
    assert_eq!(std::fs::read(&path)?, before);
    Ok(())
}

#[test]
fn v2_reopen_rejects_missing_or_stale_capture_triggers_without_repair() -> Result<()> {
    let directory = tempfile::tempdir()?;
    for stale in [false, true] {
        let path = directory.path().join(format!("working-{stale}.db"));
        let store = LocalStore::open_plaintext(&path)?;
        store.connection.execute_batch("DROP TRIGGER sync_capture_update;")?;
        if stale { store.connection.execute_batch(include_str!("sync_schema.sql"))?; }
        drop(store);
        let before = std::fs::read(&path)?;
        assert!(LocalStore::open_plaintext(&path).err().unwrap().to_string().contains("verified restore"));
        assert_eq!(std::fs::read(&path)?, before);
    }
    Ok(())
}

#[test]
fn published_v0_schema_and_pending_wal_remain_unchanged_before_conversion() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("legacy.db");
    std::fs::write(&path, include_bytes!("../../../../../../../test-cases/fixtures/db/comprehensive-synthetic.db"))?;
    let db = Connection::open(&path)?;
    witness::register_witness_functions(&db)?;
    db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;
        INSERT INTO meta(key,value) VALUES('plaintext-test-wal','committed-WAL');")?;
    let snapshot = || -> Result<Vec<(String, Vec<Vec<rusqlite::types::Value>>)>> {
        let tables = db.prepare("SELECT name FROM sqlite_schema WHERE type='table' ORDER BY name")?
            .query_map([], |r| r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        tables.into_iter().map(|table| {
            let mut statement = db.prepare(&format!("SELECT * FROM \"{table}\" ORDER BY rowid"))?;
            let width = statement.column_count();
            let rows = statement.query_map([], |r| (0..width).map(|i| r.get(i)).collect())?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok((table, rows))
        }).collect()
    };
    let before = snapshot()?;
    assert!(before.iter().any(|(table,rows)| table=="sync_outbox" && !rows.is_empty()));
    assert!(LocalStore::open_plaintext(&path).err().unwrap().to_string().contains("verified plaintext conversion"));
    assert_eq!(snapshot()?, before);
    assert_eq!(db.query_row::<i64,_,_>("PRAGMA user_version", [], |r|r.get(0))?, 0);
    assert_eq!(db.query_row::<String,_,_>("SELECT value FROM meta WHERE key='plaintext-test-wal'", [], |r|r.get(0))?, "committed-WAL");
    Ok(())
}

#[test]
fn ordinary_metadata_validation_is_preserved_for_plaintext_writes() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let store = LocalStore::open_plaintext(&directory.path().join("working.db"))?;
    store.meta_set("memory_metadata_v1_enabled", "1")?;
    let mut entry = sample()?;
    entry.metadata.artifact.as_mut().unwrap().unknown_fields.insert("unapproved".into(), serde_json::json!({"nested":true}));
    assert!(store.put_entry(&entry, "owner", &entry.updated_at, false, None, &[]).unwrap_err().to_string().contains("unsupported_metadata"));
    assert_eq!(store.count()?, 0);
    assert_eq!(store.connection.query_row::<i64,_,_>("SELECT count(*) FROM sync_outbox", [], |r| r.get(0))?, 0);
    Ok(())
}

#[test]
fn subsequent_plaintext_edit_retains_original_encrypted_provenance() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let store = LocalStore::open_plaintext(&directory.path().join("working.db"))?;
    store.meta_set("memory_metadata_v1_enabled", "1")?;
    let mut entry = sample()?;
    store.put_entry(&entry, "owner", &entry.updated_at, false, None, &[])?;
    store.connection.execute_batch("UPDATE memories SET ciphertext='retained-ciphertext',nonce='retained-nonce',embedding_enc='retained-embedding';")?;
    entry.content.push_str("changed tail");
    assert_eq!(store.put_entry(&entry, "owner", &entry.updated_at, false, Some(1), &[])?, 2);
    let original: (String,String,String) = store.connection.query_row(
        "SELECT ciphertext,nonce,embedding_enc FROM memories", [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
    assert_eq!(original, ("retained-ciphertext".into(), "retained-nonce".into(), "retained-embedding".into()));
    assert_eq!(store.entry(&entry.id)?.unwrap().0.content, entry.content);
    assert_eq!(store.connection.query_row::<i64,_,_>("SELECT count(*) FROM sync_outbox", [], |r| r.get(0))?, 2);
    Ok(())
}
