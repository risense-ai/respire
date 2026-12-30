use super::*;
use crate::transport::MemoryTransport;
use anyhow::Result;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use rusqlite::types::Value;
use sha2::{Digest, Sha256};

fn golden_db() -> Result<Vec<u8>> {
    let encoded = include_str!("../../../fixtures/legacy-1x.db.b64");
    Ok(STANDARD.decode(encoded.lines().collect::<String>())?)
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

fn backups(root: &Path) -> Result<Vec<std::path::PathBuf>> {
    Ok(std::fs::read_dir(root)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<std::io::Result<Vec<_>>>()?
        .into_iter()
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("golden.db.bak-pre-v1-"))
        })
        .collect())
}

fn rows(db: &Connection, sql: &str) -> Result<Vec<Vec<Value>>> {
    let mut statement = db.prepare(sql)?;
    let width = statement.column_count();
    let records = statement
        .query_map([], |row| (0..width).map(|i| row.get(i)).collect())?
        .collect::<rusqlite::Result<_>>()?;
    Ok(records)
}

#[test]
fn golden_1x_upgrade_preserves_columns_rows_trigger_backup_and_restart() -> Result<()> {
    let golden = golden_db()?;
    assert_eq!(
        format!("{:x}", Sha256::digest(&golden)),
        "1eb18c5943d16b54fb245a6372e0bc1d40d811e84d0de617afb75b8168e81716"
    );
    let directory = tempfile::tempdir()?;
    let root = root(&directory)?;
    let path = root.join("golden.db");
    std::fs::write(&path, golden)?;
    let legacy = Connection::open(&path)?;
    let mut snapshots = Vec::new();
    for table in [
        "memories",
        "memory_chunks",
        "meta",
        "sync_outbox",
        "sync_remote_heads",
        "query_log",
    ] {
        let columns = rows(&legacy, &format!("PRAGMA table_info({table})"))?;
        let names = columns
            .iter()
            .map(|column| match &column[1] {
                Value::Text(name) => Ok(format!("\"{name}\"")),
                _ => anyhow::bail!("invalid golden column"),
            })
            .collect::<Result<Vec<_>>>()?
            .join(",");
        let filter = if table == "meta" {
            " WHERE key LIKE 'golden_%'"
        } else {
            ""
        };
        let query = format!("SELECT {names} FROM {table}{filter} ORDER BY rowid");
        snapshots.push((table, columns, rows(&legacy, &query)?, query));
    }
    let trigger = rows(
        &legacy,
        "SELECT sql FROM sqlite_schema WHERE name='golden_legacy_sync'",
    )?;
    drop(legacy);
    for _ in 0..2 {
        let store = LocalStore::open(&path)?;
        assert_eq!(
            schema_version::require_supported(&store.connection)?,
            schema_version::CURRENT
        );
        for (table, columns, data, query) in &snapshots {
            let upgraded = rows(&store.connection, &format!("PRAGMA table_info({table})"))?;
            assert_eq!(&upgraded[..columns.len()], columns);
            assert_eq!(&rows(&store.connection, query)?, data);
        }
        assert_eq!(
            rows(
                &store.connection,
                "SELECT sql FROM sqlite_schema WHERE name='golden_legacy_sync'"
            )?,
            trigger
        );
        assert_eq!(
            rows(
                &store.connection,
                "SELECT candidates,candidate_scores FROM query_log"
            )?,
            vec![vec![
                Value::Text("[\"legacy-memory-0001\"]".into()),
                Value::Text("[0.75]".into())
            ]]
        );
        let records = store.all(true)?;
        assert_eq!(records.len(), 1);
        let keys = respire_crypto::SessionKeys::from_legacy_urk([42; 32])?;
        let entry = respire_crypto::MemoryEngine::open(&keys, &records[0])?;
        assert_eq!(entry.title, "Legacy fixture");
        assert_eq!(entry.content, "Frozen synthetic historical format sample.");
        assert_eq!(
            store
                .connection
                .query_row::<String, _, _>("PRAGMA quick_check", [], |r| r.get(0))?,
            "ok"
        );
    }
    let copies = backups(&root)?;
    assert_eq!(
        copies.len(),
        1,
        "restart must not create another migration backup"
    );
    let backup = Connection::open_with_flags(&copies[0], OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    assert_eq!(schema_version::require_supported(&backup)?, 0);
    for (_, _, data, query) in snapshots {
        assert_eq!(rows(&backup, &query)?, data);
    }
    Ok(())
}

#[test]
fn fresh_and_complete_unversioned_databases_are_stamped_once() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = root(&directory)?;
    let path = root.join("golden.db");
    let store = LocalStore::open(&path)?;
    assert_eq!(
        schema_version::require_supported(&store.connection)?,
        schema_version::CURRENT
    );
    assert!(backups(&root)?.is_empty());
    store.connection.pragma_update(None, "user_version", 0)?;
    drop(store);
    for _ in 0..2 {
        let store = LocalStore::open(&path)?;
        assert_eq!(
            schema_version::require_supported(&store.connection)?,
            schema_version::CURRENT
        );
    }
    assert_eq!(backups(&root)?.len(), 1);
    Ok(())
}

#[test]
fn detached_plaintext_conversion_preserves_legacy_wire_queue_and_rejects_wrong_keys() -> Result<()> {
    let keys = respire_crypto::SessionKeys::from_legacy_urk([42; 32])?;
    for versioned in [false, true] {
        let directory = tempfile::tempdir()?;
        let root = root(&directory)?;
        let path = root.join("golden.db");
        std::fs::write(&path, golden_db()?)?;
        if versioned { drop(LocalStore::open(&path)?); }
        if versioned {
            let db = Connection::open(&path)?;
            let definitions = db.prepare("SELECT name,sql FROM sqlite_schema WHERE type='trigger'")?
                .query_map([], |row| Ok((row.get::<_, String>(0)?,row.get::<_, String>(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for (name, sql) in definitions {
                db.execute_batch(&format!("DROP TRIGGER \"{}\"",name.replace('"',"\"\"")))?;
                db.execute_batch(&sql.replace("\r\n","\n").replace('\n',"\r\n"))?;
            }
        }
        let before = std::fs::read(&path)?;
        assert!(LocalStore::upgrade_plaintext_snapshot(&path,
            &respire_crypto::SessionKeys::from_legacy_urk([9; 32])?).is_err());
        assert_eq!(std::fs::read(&path)?, before);
        let db = Connection::open(&path)?;
        let memory_columns = rows(&db, "PRAGMA table_info(memories)")?;
        let wire_columns = memory_columns.iter().filter_map(|row| match &row[1] {
            Value::Text(name) if ["id","user","ciphertext","nonce","updated_at","deleted","dirty"].contains(&name.as_str()) => Some(name.clone()),
            _ => None,
        }).collect::<Vec<_>>().join(",");
        let wire_sql = format!("SELECT {wire_columns} FROM memories ORDER BY id");
        let wire = rows(&db, &wire_sql)?;
        let columns = rows(&db, "PRAGMA table_info(sync_outbox)")?;
        let columns = columns.iter().map(|row| match &row[1] {
            Value::Text(name) => Ok(format!("\"{}\"", name.replace('"', "\"\""))),
            _ => anyhow::bail!("invalid queue column"),
        }).collect::<Result<Vec<_>>>()?.join(",");
        let queue_sql = format!("SELECT {columns} FROM sync_outbox ORDER BY rowid");
        let queue = rows(&db, &queue_sql)?;
        drop(db);
        let expected_schema = LocalStore::plaintext_restore_schema_digest(&path)?;
        LocalStore::upgrade_plaintext_snapshot(&path, &keys)?;
        assert_eq!(LocalStore::plaintext_restore_schema_digest(&path)?, expected_schema);
        let store = LocalStore::open_plaintext(&path)?;
        assert_eq!(rows(&store.connection, &wire_sql)?, wire);
        assert_eq!(rows(&store.connection, &queue_sql)?, queue);
        let id: String = store.connection.query_row("SELECT id FROM memories", [], |row| row.get(0))?;
        let (entry, _) = store.entry(&id)?.context("converted entry missing")?;
        assert_eq!(entry.title, "Legacy fixture");
        assert_eq!(entry.content, "Frozen synthetic historical format sample.");
        assert_eq!(schema_version::require_supported(&store.connection)?, 2);
        drop(store);
        let converted = std::fs::read(&path)?;
        LocalStore::upgrade_plaintext_snapshot(&path, &keys)?;
        assert_eq!(std::fs::read(&path)?, converted);
        Connection::open(&path)?.execute_batch("ALTER TABLE memories ADD COLUMN future_schema TEXT;")?;
        assert_ne!(LocalStore::plaintext_restore_schema_digest(&path)?, expected_schema);
        let custom = LocalStore::plaintext_restore_schema_digest(&path)?;
        Connection::open(&path)?.execute_batch("CREATE TRIGGER independent_restore_guard AFTER UPDATE ON memories BEGIN SELECT 1; END;")?;
        assert_ne!(LocalStore::plaintext_restore_schema_digest(&path)?, custom);
        let custom = LocalStore::plaintext_restore_schema_digest(&path)?;
        Connection::open(&path)?.execute_batch("DROP TRIGGER independent_restore_guard;
            CREATE TRIGGER independent_restore_guard AFTER UPDATE ON memories BEGIN SELECT 2; END;")?;
        assert_ne!(LocalStore::plaintext_restore_schema_digest(&path)?, custom);
        let unrecognized = root.join("unrecognized.db");
        std::fs::write(&unrecognized, before)?;
        Connection::open(&unrecognized)?.execute_batch("DROP TRIGGER IF EXISTS sync_capture_update;
            CREATE TRIGGER sync_capture_update AFTER UPDATE ON memories BEGIN SELECT 1; END;")?;
        let before = std::fs::read(&unrecognized)?;
        assert!(LocalStore::plaintext_restore_schema_digest(&unrecognized).is_err());
        assert!(LocalStore::upgrade_plaintext_snapshot(&unrecognized, &keys).is_err());
        assert_eq!(std::fs::read(&unrecognized)?, before);
    }
    Ok(())
}

#[test]
fn converted_pending_heads_keep_ack_identity_and_do_not_emit_migration_events() -> Result<()> {
    use crate::{MemoryEngine, MemoryEntry};
    use crate::transport::protocol::Receipt;
    let keys = respire_crypto::SessionKeys::from_legacy_urk([42; 32])?;
    for (edit_before_ack, saved_conflict, later_history) in [
        (false, false, None), (true, false, None), (false, true, None),
        (false, false, Some(false)), (false, false, Some(true)),
    ] {
        let directory = tempfile::tempdir()?;
        let root = root(&directory)?;
        let path = root.join("golden.db");
        let legacy = LocalStore::open(&path)?;
        legacy.connection.execute_batch("CREATE TABLE conversion_events(value TEXT);
            CREATE TRIGGER custom_conversion_observer AFTER UPDATE ON memories
            BEGIN INSERT INTO conversion_events VALUES(NEW.id); END;
            CREATE TABLE conversion_queue_events(value TEXT);
            CREATE TRIGGER custom_queue_observer AFTER UPDATE ON sync_outbox
            BEGIN INSERT INTO conversion_queue_events VALUES(NEW.op_id); END;")?;
        let mut entry: MemoryEntry = serde_json::from_value(serde_json::json!({
            "id":"pending","kind":"Context","tags":["second","first"],"title":"Original",
            "content":"A","user":"payload-author","computer":"fixture","project":"legacy",
            "created_at":"2026-12-01T00:00:00Z","updated_at":"2026-12-02T00:00:00Z",
            "emotion":0.25,"parent_id":"","importance":"trivial","see_also":["z","a"],
            "future":{"nested":[null,{"number":7}]}
        }))?;
        // A retained transport version can contain extension fields that the
        // current ordinary metadata writer intentionally does not accept.
        legacy.put(&MemoryEngine::seal_sync_snapshot(&keys, &entry, "storage-owner")?)?;
        entry.content = "B".into();
        entry.updated_at = "2026-12-03T00:00:00Z".into();
        legacy.put(&MemoryEngine::seal_sync_snapshot(&keys, &entry, "storage-owner")?)?;
        let sent = legacy.outgoing_through(i64::MAX, Some(&keys))?;
        assert_eq!(sent.len(), 2);
        let receipt = |index: usize, status: &str| Receipt { op_id:sent[index].op_id.clone(), status:status.into(), stored_rev:index as i64+1, head_rev:index as i64+1 };
        if let Some(different_wire) = later_history {
            legacy.connection.execute("INSERT INTO sync_outbox(op_id,id,user,ciphertext,nonce,updated_at,deleted,state)
                SELECT 'later-applied',id,user,ciphertext||?1,nonce,updated_at,deleted,'applied'
                FROM sync_outbox ORDER BY seq DESC LIMIT 1", [if different_wire { "historical suffix" } else { "" }])?;
            let proof_path = root.join("legacy-ack.db");
            let mut proof = Connection::open(&proof_path)?;
            crate::transport::local::migration_backup::copy_and_check(&legacy.connection, &mut proof)?;
            drop(proof);
            let proof = LocalStore::open(&proof_path)?;
            proof.acknowledge(&sent[1..], &[receipt(1, "applied")], false)?;
            assert_eq!(proof.connection.query_row::<i64,_,_>("SELECT dirty FROM memories", [], |row| row.get(0))?, 0);
            drop(legacy);
            let before = std::fs::read(&path)?;
            let error = LocalStore::upgrade_plaintext_snapshot(&path, &keys).err().context("unrepresentable ACK version was accepted")?;
            assert!(format!("{error:#}").contains("legacy dirty head is not retained"));
            assert_eq!(std::fs::read(&path)?, before);
            continue;
        }
        let mut incoming_entry = entry.clone();
        incoming_entry.content = "Incoming different diary branch".into();
        let incoming = MemoryEngine::seal_sync_snapshot(&keys, &incoming_entry, "storage-owner")?;
        if saved_conflict {
            legacy.acknowledge(&sent[1..], &[receipt(1, "conflict_saved")], false)?;
            assert!(legacy.protects_diary_working_copy(&incoming, Some(&incoming_entry))?);
        }
        let pending = legacy.outgoing_through(i64::MAX, Some(&keys))?;
        let events = rows(&legacy.connection, "SELECT * FROM conversion_events")?;
        let queue_events = rows(&legacy.connection, "SELECT * FROM conversion_queue_events")?;
        let witness = rows(&legacy.connection, "SELECT * FROM witness_log ORDER BY seq")?;
        let audit = rows(&legacy.connection, "SELECT * FROM entry_audit ORDER BY rowid")?;
        drop(legacy);
        LocalStore::upgrade_plaintext_snapshot(&path, &keys)?;
        let store = LocalStore::open_plaintext(&path)?;
        assert_eq!(serde_json::to_value(store.outgoing_through(i64::MAX, Some(&keys))?)?, serde_json::to_value(&pending)?);
        assert_eq!(rows(&store.connection, "SELECT * FROM conversion_events")?, events);
        assert_eq!(rows(&store.connection, "SELECT * FROM conversion_queue_events")?, queue_events);
        assert_eq!(rows(&store.connection, "SELECT * FROM witness_log ORDER BY seq")?, witness);
        assert_eq!(rows(&store.connection, "SELECT * FROM entry_audit ORDER BY rowid")?, audit);
        let (converted, version) = store.entry(&entry.id)?.context("pending entry missing")?;
        assert_eq!(serde_json::to_value(&converted)?, serde_json::to_value(&entry)?);
        assert_eq!(store.connection.query_row::<String,_,_>("SELECT user FROM memories", [], |row| row.get(0))?, "storage-owner");
        if saved_conflict {
            assert!(store.protects_diary_working_copy(&incoming, Some(&incoming_entry))?);
            continue;
        }
        store.acknowledge(&sent[..1], &[receipt(0, "applied")], false)?;
        assert_eq!(store.connection.query_row::<i64,_,_>("SELECT dirty FROM memories", [], |row| row.get(0))?, 1);
        if edit_before_ack {
            entry.content = "A".into();
            store.put_entry(&entry, "storage-owner", &entry.updated_at, false, Some(version), &[])?;
        }
        store.acknowledge(&sent[1..], &[receipt(1, "applied")], false)?;
        assert_eq!(store.connection.query_row::<i64,_,_>("SELECT dirty FROM memories", [], |row| row.get(0))?, i64::from(edit_before_ack));
        if edit_before_ack {
            assert_eq!(rows(&store.connection, "SELECT * FROM conversion_events")?.len(), events.len()+1);
            assert_eq!(rows(&store.connection, "SELECT * FROM witness_log ORDER BY seq")?.len(), witness.len()+1);
            assert!(store.witness_verify()?.intact);
        }
    }
    Ok(())
}

#[test]
fn conversion_preserves_anomalous_protected_diary_history_by_refusing_the_cutover() -> Result<()> {
    let keys = respire_crypto::SessionKeys::from_legacy_urk([42; 32])?;
    for shape in ["older_outbox", "conflict_saved", "legacy_rejected"] {
        let directory = tempfile::tempdir()?;
        let path = root(&directory)?.join("source.db");
        std::fs::write(&path, golden_db()?)?;
        let legacy = LocalStore::open(&path)?;
        let original = legacy.all(true)?.remove(0);
        let mut entry = crate::MemoryEngine::open(&keys, &original)?;
        entry.importance = "trivial".into();
        entry.updated_at = "2026-12-28T00:00:00Z".into();
        let wire = crate::MemoryEngine::seal_sync_snapshot(&keys, &entry, &original.user)?;
        legacy.put(&wire)?;
        legacy.meta_set("sync_v2_epoch", "fixture-epoch")?;
        if shape == "older_outbox" {
            let op = legacy.outgoing_through(i64::MAX, Some(&keys))?.pop().context("missing diary edit")?;
            legacy.acknowledge(std::slice::from_ref(&op), &[crate::transport::protocol::Receipt {
                op_id:op.op_id.clone(),status:"conflict_saved".into(),stored_rev:1,head_rev:1,
            }], false)?;
            legacy.connection.execute_batch("INSERT INTO sync_outbox(op_id,id,user,ciphertext,nonce,updated_at,deleted,state)
                SELECT 'later-retained-operation',id,user,ciphertext||'unreadable historical suffix',nonce,updated_at,deleted,'applied'
                FROM sync_outbox ORDER BY seq DESC LIMIT 1;")?;
        } else {
            legacy.connection.execute("INSERT INTO sync_inbox(epoch,rev,id,status,wire) VALUES('fixture-epoch',1,?1,?2,?3)",
                rusqlite::params![entry.id,shape,serde_json::to_string(&wire)?])?;
        }
        let mut incoming_entry = entry.clone();
        incoming_entry.content = "different diary branch".into();
        let incoming = crate::MemoryEngine::seal_sync_snapshot(&keys, &incoming_entry, &original.user)?;
        assert!(legacy.protects_diary_working_copy(&incoming, Some(&incoming_entry))?);
        drop(legacy);
        let before = std::fs::read(&path)?;
        let error = LocalStore::upgrade_plaintext_snapshot(&path, &keys).err().context("unrepresentable protection was accepted")?;
        assert!(format!("{error:#}").contains("conflict protection cannot be represented"));
        assert_eq!(std::fs::read(&path)?, before);
    }
    Ok(())
}

#[test]
fn live_upgrade_keeps_committed_wal_backup_and_reopens_without_another_transition() -> Result<()> {
    let keys = respire_crypto::SessionKeys::from_legacy_urk([42; 32])?;
    let directory = tempfile::tempdir()?;
    let root = root(&directory)?;
    let path = root.join("source.db");
    std::fs::write(&path, golden_db()?)?;
    let legacy = LocalStore::open(&path)?;
    legacy.connection.execute_batch("PRAGMA wal_autocheckpoint=0;")?;
    let stored = legacy.all(true)?.remove(0);
    let mut entry = crate::MemoryEngine::open(&keys, &stored)?;
    entry.content = format!("{}\ncommitted WAL \u{5c3e}\u{90e8}", "Unicode \u{6587}\u{5b57}\n".repeat(90));
    entry.updated_at = "2026-12-28T00:00:00Z".into();
    legacy.put(&crate::MemoryEngine::seal_sync_snapshot(&keys, &entry, &stored.user)?)?;
    let original_queue = rows(&legacy.connection, "SELECT * FROM sync_outbox ORDER BY seq")?;
    let original_wires = rows(&legacy.connection, "SELECT id,user,ciphertext,nonce,updated_at,dirty FROM memories")?;
    assert!(std::fs::metadata(root.join("source.db-wal"))?.len() > 0);
    let outcome = LocalStore::upgrade_plaintext_library(&path, &keys)?.context("no legacy upgrade")?;
    assert!(outcome.post_commit_warning.is_none());
    let backups = std::fs::read_dir(&root)?.map(|row| row.map(|row| row.path()))
        .collect::<std::io::Result<Vec<_>>>()?.into_iter()
        .filter(|path| path.file_name().is_some_and(|name| name.to_string_lossy().starts_with("source.db.bak-pre-v2-")))
        .collect::<Vec<_>>();
    assert_eq!(backups.len(), 1);
    let backup = Connection::open_with_flags(&backups[0], OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    assert_eq!(schema_version::require_supported(&backup)?, 1);
    assert_eq!(rows(&backup, "SELECT * FROM sync_outbox ORDER BY seq")?, original_queue);
    assert_eq!(rows(&backup, "SELECT id,user,ciphertext,nonce,updated_at,dirty FROM memories")?, original_wires);
    assert_eq!(crate::MemoryEngine::open(&keys, &stored)?.content, "Frozen synthetic historical format sample.");
    let store = LocalStore::open_plaintext(&path)?;
    assert_eq!(serde_json::to_value(store.entry(&entry.id)?.context("converted live head missing")?.0)?, serde_json::to_value(entry)?);
    drop(store);
    assert!(LocalStore::upgrade_plaintext_library(&path, &keys)?.is_none());
    assert!(!std::fs::read_dir(&root)?.any(|row| row.is_ok_and(|row| row.file_name().to_string_lossy().starts_with(".plaintext-upgrade-"))));
    Ok(())
}

#[test]
fn conversion_keeps_recoverable_and_purged_tombstones_distinct() -> Result<()> {
    let keys = respire_crypto::SessionKeys::from_legacy_urk([42; 32])?;
    for purged in [false, true] {
        let directory = tempfile::tempdir()?;
        let path = root(&directory)?.join("source.db");
        std::fs::write(&path, golden_db()?)?;
        let legacy = LocalStore::open(&path)?;
        let original = legacy.all(true)?.remove(0);
        if purged { legacy.purge_entry(&original.id)?; }
        else { legacy.forget(&original.id)?; }
        let wire = rows(&legacy.connection, "SELECT ciphertext,nonce,updated_at,deleted,dirty FROM memories")?;
        let queue = serde_json::to_value(legacy.outgoing_through(i64::MAX, Some(&keys))?)?;
        drop(legacy);
        LocalStore::upgrade_plaintext_snapshot(&path, &keys)?;
        let store = LocalStore::open_plaintext(&path)?;
        assert_eq!(rows(&store.connection, "SELECT ciphertext,nonce,updated_at,deleted,dirty FROM memories")?, wire);
        assert_eq!(serde_json::to_value(store.outgoing_through(i64::MAX, Some(&keys))?)?, queue);
        let (entry, _) = store.entry(&original.id)?.context("tombstone disappeared")?;
        assert_eq!(entry.content, if purged { "" } else { "Frozen synthetic historical format sample." });
        assert_eq!(store.all(true)?.len(), 1);
        assert!(store.all(false)?.is_empty());
    }
    Ok(())
}

#[test]
fn conversion_recovers_payload_parent_without_a_column_and_keeps_historical_replacements() -> Result<()> {
    use crate::MemoryEngine;
    let keys = respire_crypto::SessionKeys::from_legacy_urk([42; 32])?;
    let directory = tempfile::tempdir()?;
    let path = root(&directory)?.join("source.db");
    std::fs::write(&path, golden_db()?)?;
    let original = LocalStore::open(&path)?.all(true)?.remove(0);
    let mut entry = MemoryEngine::open(&keys, &original)?;
    entry.parent_id = "payload-parent".into();
    entry.superseded_by = "replacement".into();
    let wire = MemoryEngine::seal_sync_snapshot(&keys, &entry, &original.user)?;
    // Minimal encrypted v0 shape: parent existed in the authenticated payload
    // before all historical installations had the additive lookup column.
    std::fs::remove_file(&path)?;
    let db = Connection::open(&path)?;
    db.execute_batch("CREATE TABLE memories(id TEXT PRIMARY KEY,user TEXT,ciphertext TEXT,nonce TEXT,
        created_at TEXT,updated_at TEXT,superseded_by TEXT,dirty INTEGER NOT NULL DEFAULT 0);")?;
    db.execute("INSERT INTO memories(id,user,ciphertext,nonce,created_at,updated_at,superseded_by) VALUES(?1,?2,?3,?4,?5,?6,?7)",
        rusqlite::params![wire.id,wire.user,wire.ciphertext,wire.nonce,entry.created_at,wire.updated_at,entry.superseded_by])?;
    drop(db);
    let untracked = path.with_file_name("untracked.db");
    std::fs::copy(&path, &untracked)?;
    Connection::open(&untracked)?.execute_batch("ALTER TABLE memories DROP COLUMN dirty;")?;
    let before = std::fs::read(&untracked)?;
    let error = LocalStore::upgrade_plaintext_snapshot(&untracked, &keys).err().context("untracked legacy edits were accepted")?;
    assert!(format!("{error:#}").contains("no original dirty state or queue"));
    assert_eq!(std::fs::read(&untracked)?, before);
    LocalStore::upgrade_plaintext_snapshot(&path, &keys)?;
    let store = LocalStore::open_plaintext(&path)?;
    let (converted, _) = store.entry(&entry.id)?.context("historical entry missing")?;
    assert_eq!(serde_json::to_value(converted)?, serde_json::to_value(entry)?);
    Ok(())
}

#[test]
fn conversion_refuses_unrepresented_dirty_heads_and_unrecoverable_text_without_writing() -> Result<()> {
    let keys = respire_crypto::SessionKeys::from_legacy_urk([42; 32])?;
    for mutation in [
        "UPDATE memories SET dirty=1; DELETE FROM sync_outbox;",
        "UPDATE memories SET dirty=1; UPDATE sync_outbox SET state='applied';",
        "UPDATE memories SET dirty=1; INSERT INTO sync_outbox(op_id,id,user,ciphertext,nonce,updated_at,deleted)
         SELECT 'newer-unmatched',id,user,ciphertext||'different retained body',nonce,updated_at,deleted FROM sync_outbox ORDER BY seq DESC LIMIT 1;",
        "UPDATE memories SET deleted=1,dirty=0,ciphertext='',nonce='',content_head='unrecoverable residue';",
    ] {
        let directory = tempfile::tempdir()?;
        let path = root(&directory)?.join("source.db");
        std::fs::write(&path, golden_db()?)?;
        let legacy = LocalStore::open(&path)?;
        legacy.connection.execute_batch(mutation)?;
        drop(legacy);
        let before = std::fs::read(&path)?;
        assert!(LocalStore::upgrade_plaintext_snapshot(&path, &keys).is_err());
        assert_eq!(std::fs::read(&path)?, before);
    }
    Ok(())
}

#[test]
fn pending_cleanup_is_task_scoped_and_status_uses_sql_aggregates() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let store = LocalStore::open(&directory.path().join("fresh.db"))?;
    store.meta_set("embedding_pending_task_v1", r#"{"id":"current"}"#)?;
    store.meta_set("embedding_pending_selection_v1", "candidate")?;
    store.meta_set("incumbent-witness", "unchanged")?;
    store.clear_pending_selection(Some("stale"))?;
    assert_eq!(
        store.meta_get("embedding_pending_selection_v1")?.as_deref(),
        Some("candidate")
    );
    store.clear_pending_selection(Some("current"))?;
    assert_eq!(store.meta_get("embedding_pending_selection_v1")?, None);
    assert_eq!(store.meta_get("embedding_pending_task_v1")?, None);
    store.meta_set("embedding_pending_selection_v1", "orphan")?;
    store.clear_pending_selection(None)?;
    assert_eq!(store.meta_get("embedding_pending_selection_v1")?, None);
    assert_eq!(
        store.meta_get("incumbent-witness")?.as_deref(),
        Some("unchanged")
    );
    assert_eq!(store.status_summary()?, (0, 0, None));
    store.connection.execute_batch(
        "INSERT INTO memories(id,updated_at,deleted) VALUES('live','2026-11-26',0),('deleted','2026-11-27',1);"
    )?;
    assert_eq!(store.status_summary()?, (2, 1, Some("2026-11-27".into())));
    Ok(())
}

#[test]
fn failed_legacy_ddl_keeps_original_schema_and_version() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = root(&directory)?;
    let path = root.join("golden.db");
    std::fs::write(&path, golden_db()?)?;
    let db = Connection::open(&path)?;
    db.execute_batch("CREATE TABLE idx_memories_updated(wrong TEXT);")?;
    let before = rows(&db, "SELECT type,name,sql FROM sqlite_schema ORDER BY name")?;
    drop(db);
    assert!(LocalStore::open(&path).is_err());
    let db = Connection::open(&path)?;
    assert_eq!(
        rows(&db, "SELECT type,name,sql FROM sqlite_schema ORDER BY name")?,
        before
    );
    assert_eq!(schema_version::require_supported(&db)?, 0);
    assert_eq!(backups(&root)?.len(), 1);
    Ok(())
}
