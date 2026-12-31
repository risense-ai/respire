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
fn complete_plaintext_roundtrip_is_readable_with_stock_sqlite() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("working.db");
    let entry = sample()?;
    let store = LocalStore::open_plaintext(&path)?;
    store.meta_set("memory_metadata_v1_enabled", "1")?;
    assert_eq!(store.put_entry(&entry, "storage-owner", "2026-12-03T00:00:00Z", false, None)?, 1);
    assert_eq!(serde_json::to_value(store.entry(&entry.id)?.unwrap().0)?, serde_json::to_value(&entry)?);
    drop(store);
    let db = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let actual: (String, String, String, String, String, String) = db.query_row(
        "SELECT content,user,payload_user,updated_at,payload_updated_at,content_head FROM memories",
        [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?)))?;
    assert_eq!(actual, (entry.content.clone(), "storage-owner".into(), entry.user.clone(),
        "2026-12-03T00:00:00Z".into(),entry.updated_at.clone(),entry.content.chars().take(500).collect()));
    assert_eq!(db.query_row::<i64,_,_>("PRAGMA user_version", [], |r| r.get(0))?, 3);
    drop(db);
    let reopened = LocalStore::open_plaintext(&path)?;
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
        store.put_entry(&entry, "owner", "2026-12-03T00:00:00Z", false, expected)?;
        let generation = store.active_generation_key()?;
        if let Some(old) = expected {
            assert_eq!(store.entry(&entry.id)?.unwrap().0.content, entry.content);
            assert!(!store.set_artifact(&entry.id, &[9], &format!("v:{old}"))?);
            assert!(store.active_indexed_memory_exact(&entry.id, &generation)?.unwrap().local_artifact.is_empty(),
                "tail edit returned stale artifact");
            assert_eq!(store.pending_candidate_counts(&generation)?, (0, 1));
        }
        let version = expected.unwrap_or(0) + 1;
        assert!(store.set_artifact(&entry.id, &[1, 2], &format!("v:{version}"))?);
        assert_eq!(store.active_indexed_memory_exact(&entry.id, &generation)?.unwrap().local_artifact, [1, 2]);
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
    assert_eq!(store.all(false)?[0].local_artifact, [1, 2]);
    assert!(!store.set_artifact(&entry.id, &[9], "v:3")?);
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
    store.put_entry(&entry, "owner", &entry.updated_at, false, None)?;
    store.connection.execute("UPDATE memories SET embedding=X'01020304' WHERE id=?1", [&entry.id])?;
    let revision = store.memory_revision()?;
    let witness = store.witness_verify()?.head;
    store.connection.execute_batch("CREATE TRIGGER fail_queue BEFORE INSERT ON sync_outbox BEGIN SELECT RAISE(ABORT,'queue failure'); END;")?;
    entry.content.push_str("should roll back");
    let error = store.put_entry(&entry, "owner", &entry.updated_at, false, Some(1)).unwrap_err();
    assert!(error.to_string().contains("queue failure"));
    assert_eq!(store.entry(&entry.id)?.unwrap().0.content, sample()?.content);
    assert_eq!(store.entry(&entry.id)?.unwrap().1, 1);
    assert_eq!(store.memory_revision()?, revision);
    assert_eq!(store.witness_verify()?.head, witness);
    assert!(store.forget(&entry.id).is_err());
    assert_eq!(store.entry(&entry.id)?.unwrap().1, 1);
    let mut new_entry = entry.clone();
    new_entry.id = "new-id".into();
    assert!(store.put_entry(&new_entry, "owner", &entry.updated_at, false, None).is_err());
    assert!(store.entry(&new_entry.id)?.is_none());
    assert_eq!(store.memory_revision()?, revision);
    assert_eq!(store.witness_verify()?.head, witness);
    store.connection.execute_batch("DROP TRIGGER fail_queue;")?;
    assert!(store.put_entry(&entry, "owner", &entry.updated_at, false, Some(0)).unwrap_err().is::<MemorySourceChanged>());
    assert_eq!(store.entry(&entry.id)?.unwrap().1, 1);

    let grouped_edit = |expected| store.write_transaction(|| {
        assert_eq!(store.put_entry(&new_entry, "owner", &entry.updated_at, false, None)?, 1);
        store.put_entry(&entry, "owner", &entry.updated_at, false, Some(expected))
    });
    let error = grouped_edit(0).unwrap_err();
    assert!(error.is::<MemorySourceChanged>(), "{error:#}");
    assert!(store.entry(&new_entry.id)?.is_none());
    assert_eq!(store.memory_revision()?, revision);
    assert_eq!(store.witness_verify()?.head, witness);
    assert_eq!(store.connection.query_row::<i64,_,_>("SELECT count(*) FROM sync_outbox", [], |r| r.get(0))?, 1);

    assert_eq!(grouped_edit(1)?, 2);
    assert_eq!(store.entry(&new_entry.id)?.unwrap().1, 1);
    assert_eq!(store.entry(&entry.id)?.unwrap().0.content, entry.content);
    let versions = store.connection.prepare("SELECT id,local_version FROM sync_outbox ORDER BY seq")?
        .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    assert_eq!(versions, [(entry.id.clone(), 1), (new_entry.id, 1), (entry.id.clone(), 2)]);
    let stored: (String, Vec<u8>) = store.connection.query_row(
        "SELECT user,embedding FROM memories WHERE id=?1", [&entry.id], |row| Ok((row.get(0)?, row.get(1)?)))?;
    assert_eq!(stored, ("owner".into(), vec![1, 2, 3, 4]));
    Ok(())
}

#[test]
fn concurrent_entry_edits_commit_only_one_version() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("working.db");
    let store = LocalStore::open_plaintext(&path)?;
    store.meta_set("memory_metadata_v1_enabled", "1")?;
    let entry = sample()?;
    let version = store.put_entry(&entry, "owner", &entry.updated_at, false, None)?;
    let other = LocalStore::open_plaintext(&path)?;
    let start = std::sync::Barrier::new(2);
    let edit = |writer: &LocalStore, suffix: &str| {
        let mut edited = entry.clone();
        edited.content.push_str(suffix);
        start.wait();
        writer.put_entry(&edited, "owner", &edited.updated_at, false, Some(version))
    };
    let (first, second) = std::thread::scope(|scope| {
        let worker = scope.spawn(move || edit(&other, "B"));
        (edit(&store, "A"), worker.join().unwrap())
    });
    let winner = match (first, second) {
        (Ok(2), Err(error)) if error.is::<MemorySourceChanged>() => "A",
        (Err(error), Ok(2)) if error.is::<MemorySourceChanged>() => "B",
        results => panic!("unexpected concurrent edits: {results:?}"),
    };
    assert_eq!(store.entry(&entry.id)?.unwrap().0.content, format!("{}{winner}", entry.content));
    assert_eq!(store.connection.query_row::<i64,_,_>("SELECT count(*) FROM sync_outbox", [], |r| r.get(0))?, 2);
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
    store.put_entry(&entry, "owner", &entry.updated_at, false, None)?;
    store.connection.execute_batch("UPDATE memories SET dirty=0; UPDATE sync_outbox SET state='applied';")?;
    let revision = store.memory_revision()?;
    let witness = store.witness_verify()?.head;
    assert_eq!(store.put_entry(&entry, "owner", &entry.updated_at, false, Some(1))?, 1);
    assert_eq!(store.memory_revision()?, revision);
    assert_eq!(store.witness_verify()?.head, witness);
    assert_eq!(store.connection.query_row::<i64,_,_>("SELECT dirty FROM memories", [], |r| r.get(0))?, 0);
    assert_eq!(store.connection.query_row::<i64,_,_>("SELECT count(*) FROM sync_outbox", [], |r| r.get(0))?, 1);
    Ok(())
}

#[test]
fn ordinary_writers_refuse_v3_but_read_only_inspection_remains_available() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("working.db");
    drop(LocalStore::open_plaintext(&path)?);
    for open in [LocalStore::open, LocalStore::open_existing, LocalStore::open_existing_device_space] {
        assert!(open(&path).err().unwrap().to_string().contains("explicit local writer"));
    }
    assert_eq!(LocalStore::open_read_only(&path)?.count()?, 0);
    Ok(())
}

#[test]
fn v3_reopen_rejects_missing_or_stale_capture_triggers_without_repair() -> Result<()> {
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
    assert!(store.put_entry(&entry, "owner", &entry.updated_at, false, None).unwrap_err().to_string().contains("unsupported_metadata"));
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
    store.put_entry(&entry, "owner", &entry.updated_at, false, None)?;
    store.connection.execute_batch("UPDATE memories SET ciphertext='retained-ciphertext',nonce='retained-nonce',embedding_enc='retained-embedding';")?;
    entry.content.push_str("changed tail");
    assert_eq!(store.put_entry(&entry, "owner", &entry.updated_at, false, Some(1))?, 2);
    let original: (String,String,String) = store.connection.query_row(
        "SELECT ciphertext,nonce,embedding_enc FROM memories", [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
    assert_eq!(original, ("retained-ciphertext".into(), "retained-nonce".into(), "retained-embedding".into()));
    assert_eq!(store.entry(&entry.id)?.unwrap().0.content, entry.content);
    assert_eq!(store.connection.query_row::<i64,_,_>("SELECT count(*) FROM sync_outbox", [], |r| r.get(0))?, 2);
    Ok(())
}

#[test]
fn cold_resident_and_diary_search_each_batch_live_bodies_once() -> Result<()> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static READS: AtomicUsize = AtomicUsize::new(0);
    let dir = tempfile::tempdir()?;
    let mut store = LocalStore::open_plaintext(&dir.path().join("batch.db"))?;
    let mut entry = sample()?;
    entry.metadata = Default::default();
    for i in 0..12 {
        entry.id = format!("batch-{i}");
        entry.importance = if i < 10 { "trivial" } else { "important" }.into();
        store.put_entry(&entry, "owner", &entry.updated_at, false, None)?;
    }
    store.connection.trace(Some(|sql| {
        if sql.contains("FROM json_each(") && sql.contains("CROSS JOIN memories") {
            READS.fetch_add(1, Ordering::Relaxed);
        }
    }));
    let (_, rows, _, bodies) = store.resident_delta(None)?;
    assert_eq!((rows.len(), bodies.len(), READS.swap(0, Ordering::Relaxed)), (12, 12, 1));
    let (diaries, bodies) = store.diary_search_entries()?;
    assert_eq!((diaries.len(), bodies.len(), READS.load(Ordering::Relaxed)), (10, 10, 1));
    for ((row, version), body) in diaries.iter().zip(bodies) {
        assert_eq!((&row.id, version.as_deref()), (&body.entry.id, Some("v:1")));
        assert_eq!(body.entry.importance, "trivial");
        assert_eq!(body.entry.content, entry.content);
    }
    Ok(())
}
