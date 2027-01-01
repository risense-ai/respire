use super::*;
use crate::SessionKeys;
use rusqlite::types::Value;

fn fixture() -> Result<(tempfile::TempDir, std::path::PathBuf, LocalStore)> {
    let temporary = tempfile::tempdir()?;
    #[cfg(windows)]
    let root = respire_spawn::owner_credential::LocalSpaceNamespace::make_fixture_installation(
        &temporary.path().canonicalize()?,
    )?;
    #[cfg(not(windows))]
    let root = temporary.path().canonicalize()?;
    let path = root.join("legacy.db");
    let store = LocalStore::open(&path)?;
    Ok((temporary, path, store))
}

fn payload(contract: u8) -> Result<PayloadV2> {
    let mut value = serde_json::json!({
        "kind": "context", "tags": "alpha,beta", "title": "Legacy title",
        "content": "\u{1f680}\u{4e2d}a".repeat(220), "user": "original-author",
        "computer": "legacy-computer", "project": "legacy-project",
        "created_at": "2026-01-01T00:00:00.000Z",
        "updated_at": "2026-01-02T00:00:00.000Z",
        "parent_id": "legacy-parent", "importance": "important",
        "device": "first-device", "modified_by": "last-device",
        "emotion": 0.75, "supersedes": "previous", "superseded_by": "next",
        "see_also": ["related-a", "related-b"],
        "extension": {"nested": [1, true, "preserved"]}
    });
    if contract != 0 {
        let revision = format!("sha256:{}", "a".repeat(64));
        value.as_object_mut().context("payload object")?.extend(
            serde_json::json!({
                "memory_contract": contract, "kind": "hypothesis",
                "summary": "Legacy summary",
                "source_refs": [{"id": "11111111-1111-4111-8111-111111111111",
                    "revision": revision, "required": true}],
                "valid_until": "2028-01-01T00:00:00.000Z",
                "review_at": "2027-02-01T00:00:00.000Z",
                "artifact": {"path": "src/example.rs", "repo": "fixture",
                    "commit": "abc", "purpose": "migration coverage"},
                "verification": {"record_revision": revision, "claim": "synthetic claim",
                    "scope": {"project": "fixture"},
                    "evidence": [{"kind": "run", "locator": "fixture:test", "revision": revision}],
                    "method": "synthetic test",
                    "confirmed_by": {"kind": "human", "id": "fixture", "event_id": "event"},
                    "confirmed_at": "2026-01-03T00:00:00.000Z"}
            })
            .as_object()
            .context("metadata object")?
            .clone(),
        );
    }
    Ok(serde_json::from_value(value)?)
}

fn insert_raw(
    store: &LocalStore,
    keys: &SessionKeys,
    id: &str,
    json: &str,
    dirty: bool,
    deleted: bool,
) -> Result<()> {
    let (nonce, ciphertext) = keys.encrypt_content(json)?;
    store.connection.execute(
        "INSERT INTO memories(id,user,ciphertext,nonce,updated_at,dirty,deleted,embedding_enc)
         VALUES(?1,'sync-owner',?2,?3,'2026-02-01T00:00:00.000Z',?4,?5,'retained-vector')",
        params![id, ciphertext, nonce, dirty, deleted],
    )?;
    store.connection.execute(
        "INSERT INTO core_artifacts VALUES(?1,'fixture-model',?2,X'010203')",
        params![id, ciphertext],
    )?;
    Ok(())
}

fn insert(
    store: &LocalStore,
    keys: &SessionKeys,
    id: &str,
    p: &PayloadV2,
    dirty: bool,
    deleted: bool,
) -> Result<()> {
    insert_raw(store, keys, id, &serde_json::to_string(p)?, dirty, deleted)
}

fn rows(db: &Connection, sql: &str) -> Result<Vec<Vec<Value>>> {
    let mut statement = db.prepare(sql)?;
    let width = statement.column_count();
    let records = statement
        .query_map([], |row| (0..width).map(|i| row.get(i)).collect())?
        .collect::<rusqlite::Result<_>>()?;
    Ok(records)
}

fn protected(db: &Connection) -> Result<Vec<Vec<Vec<Value>>>> {
    [
        "SELECT id,user,ciphertext,nonce,embedding_enc,updated_at,dirty,deleted,purged FROM memories ORDER BY id",
        "SELECT * FROM sync_outbox ORDER BY seq",
        "SELECT * FROM witness_log ORDER BY seq",
        "SELECT * FROM core_artifacts ORDER BY memory_id,model",
        "SELECT name,sql FROM sqlite_schema ORDER BY name",
    ].iter().map(|sql| rows(db, sql)).collect()
}

fn complete(db: &Connection) -> Result<Vec<Vec<Vec<Value>>>> {
    let mut snapshot = protected(db)?;
    for sql in [
        "SELECT * FROM memories ORDER BY id",
        "SELECT * FROM meta ORDER BY key",
        "SELECT * FROM retrieval_revision",
        "SELECT * FROM retrieval_changes ORDER BY memory_id",
    ] {
        snapshot.push(rows(db, sql)?);
    }
    Ok(snapshot)
}

fn backups(path: &Path) -> Result<Vec<std::path::PathBuf>> {
    let prefix = format!("{}.bak-pre-v2-", path.file_name().context("filename")?.to_string_lossy());
    let mut found = Vec::new();
    for entry in std::fs::read_dir(path.parent().context("parent")?)? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().starts_with(&prefix) {
            found.push(entry.path());
        }
    }
    Ok(found)
}

#[test]
fn local_only_requires_credentials_without_mutations_or_backup() -> Result<()> {
    let (_temporary, path, store) = fixture()?;
    let keys = SessionKeys::from_urk([17; 32])?;
    insert(&store, &keys, "legacy", &payload(0)?, true, false)?;
    let before = complete(&store.connection)?;
    let changes = store.connection.total_changes();
    assert!(store.has_unmigrated_ciphertext()?);
    assert_eq!(
        store.migrate_legacy_ciphertext(&SessionKeys::local_only()).err().context("expected credential error")?.to_string(),
        "legacy encrypted library requires credentials to unlock and upgrade"
    );
    assert_eq!(complete(&store.connection)?, before);
    assert_eq!(store.connection.total_changes(), changes);
    assert!(backups(&path)?.is_empty());
    Ok(())
}

#[test]
fn wrong_key_and_late_decryption_failure_leave_every_row_unchanged() -> Result<()> {
    let (_temporary, _path, store) = fixture()?;
    let keys = SessionKeys::from_urk([18; 32])?;
    let wrong = SessionKeys::from_urk([19; 32])?;
    insert(&store, &keys, "a-valid", &payload(1)?, true, false)?;
    insert(&store, &wrong, "z-wrong-key", &payload(0)?, false, true)?;
    let before = complete(&store.connection)?;
    let changes = store.connection.total_changes();
    for candidate in [&SessionKeys::from_urk([20; 32])?, &keys] {
        assert!(store.migrate_legacy_ciphertext(candidate).is_err());
        assert_eq!(complete(&store.connection)?, before);
        assert_eq!(store.connection.total_changes(), changes);
    }
    Ok(())
}

#[test]
fn valid_key_backfills_all_fields_preserves_authority_and_is_idempotent() -> Result<()> {
    let (_temporary, path, store) = fixture()?;
    let keys = SessionKeys::from_urk([21; 32])?;
    for (id, contract, dirty, deleted) in
        [("clean", 0, false, false), ("dirty", 1, true, false), ("tombstone", 1, true, true)]
    {
        insert(&store, &keys, id, &payload(contract)?, dirty, deleted)?;
    }
    let before = protected(&store.connection)?;
    let original_rows = rows(&store.connection, "SELECT * FROM memories ORDER BY id")?;
    assert_eq!(store.migrate_legacy_ciphertext(&keys)?, 3);
    assert_eq!(protected(&store.connection)?, scrubbed_snapshot(before));
    assert!(!store.has_unmigrated_ciphertext()?);
    for (id, contract) in [("clean", 0), ("dirty", 1), ("tombstone", 1)] {
        let memory = store.memory_exact(id)?.context("migrated row")?;
        let mut expected = payload(contract)?;
        expected.updated_at = "2026-02-01T00:00:00.000Z".into();
        assert_eq!(serde_json::to_value(memory.to_payload_v2())?, serde_json::to_value(&expected)?);
        assert_eq!(
            memory.local_content_head,
            expected.content.chars().take(500).collect::<String>()
        );
        assert_eq!(memory.local_content_head.chars().count(), 500);
        assert!(memory.local_plain.content.chars().count() > 500);
        assert_eq!(memory.local_plain.author, expected.user);
        assert!(memory.ciphertext.is_empty());
        assert!(memory.nonce.is_empty());
        assert!(memory.embedding_enc.is_empty());
        assert!(memory.local_plain.source_token.starts_with("v2:"));
        assert_eq!(memory.local_plain.source_token.len(), 35);
        assert!(memory.local_plain.has_plaintext);
    }
    assert_eq!(
        store.connection.query_row::<String, _, _>(
            "SELECT value FROM meta WHERE key='memory_metadata_v1_enabled'",
            [],
            |r| r.get(0)
        )?,
        "1"
    );
    let images = backups(&path)?;
    assert_eq!(images.len(), 1);
    let backup = Connection::open_with_flags(&images[0], OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    quick_check(&backup)?;
    assert_eq!(rows(&backup, "SELECT * FROM memories ORDER BY id")?, original_rows);
    let migrated = complete(&store.connection)?;
    let changes = store.connection.total_changes();
    assert_eq!(store.migrate_legacy_ciphertext(&SessionKeys::local_only())?, 0);
    assert_eq!(store.migrate_legacy_ciphertext(&keys)?, 0);
    assert_eq!(store.connection.total_changes(), changes);
    assert_eq!(complete(&store.connection)?, migrated);
    assert_eq!(backups(&path)?, images);
    assert!(store.witness_verify()?.intact);
    let events: i64 =
        store.connection.query_row("SELECT count(*) FROM witness_log", [], |r| r.get(0))?;
    store.connection.execute(
        "UPDATE memories SET source_token='v2:real-edit',content=content || '!' WHERE id='clean'",
        [],
    )?;
    assert_eq!(
        store.connection.query_row::<i64, _, _>(
            "SELECT count(*) FROM core_artifacts WHERE memory_id='clean'",
            [],
            |r| r.get(0)
        )?,
        0
    );
    assert_eq!(
        store
            .connection
            .query_row::<i64, _, _>("SELECT count(*) FROM witness_log", [], |r| r.get(0))?,
        events + 1
    );
    Ok(())
}

#[test]
fn malformed_payload_or_kind_rolls_back_the_entire_batch() -> Result<()> {
    for invalid in [
        "not-json".to_owned(),
        "{}".into(),
        {
            let mut value = serde_json::to_value(payload(0)?)?;
            value["kind"] = serde_json::json!("unknown-kind");
            value.to_string()
        },
        {
            let mut value = serde_json::to_value(payload(1)?)?;
            value["kind"] = serde_json::json!(" Hypothesis ");
            value.to_string()
        },
        {
            let mut value = serde_json::to_value(payload(1)?)?;
            value["memory_contract"] = serde_json::json!(2);
            value.to_string()
        },
    ] {
        let (_temporary, _path, store) = fixture()?;
        let keys = SessionKeys::from_urk([22; 32])?;
        insert(&store, &keys, "a-valid", &payload(1)?, true, false)?;
        insert_raw(&store, &keys, "z-invalid", &invalid, true, false)?;
        let before = complete(&store.connection)?;
        let changes = store.connection.total_changes();
        assert!(store.migrate_legacy_ciphertext(&keys).is_err());
        assert_eq!(complete(&store.connection)?, before);
        assert_eq!(store.connection.total_changes(), changes);
    }
    Ok(())
}

#[test]
fn sql_failure_restores_rows_gate_and_trigger_definitions() -> Result<()> {
    let (_temporary, _path, store) = fixture()?;
    let keys = SessionKeys::from_urk([23; 32])?;
    insert(&store, &keys, "a-valid", &payload(1)?, true, false)?;
    insert(&store, &keys, "z-rejected", &payload(1)?, true, false)?;
    store.connection.execute_batch(
        "CREATE TRIGGER reject_backfill BEFORE UPDATE OF content ON memories
        WHEN NEW.id='z-rejected' BEGIN SELECT RAISE(ABORT,'synthetic backfill failure'); END;",
    )?;
    let before = complete(&store.connection)?;
    assert!(store.migrate_legacy_ciphertext(&keys).is_err());
    assert_eq!(complete(&store.connection)?, before);
    store.connection.execute_batch("DROP TRIGGER reject_backfill")?;
    assert_eq!(store.migrate_legacy_ciphertext(&keys)?, 2);
    Ok(())
}

#[test]
fn detached_upgrade_sets_version_without_backup_and_preserves_ledger() -> Result<()> {
    let (_temporary, path, store) = fixture()?;
    let keys = SessionKeys::from_urk([24; 32])?;
    insert(&store, &keys, "legacy", &payload(1)?, true, false)?;
    store.connection.execute_batch("PRAGMA user_version=1; PRAGMA wal_checkpoint(TRUNCATE);")?;
    let before = protected(&store.connection)?;
    drop(store);
    upgrade_verified_restore_stage(&path, &keys)?;
    let db = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    assert_eq!(protected(&db)?, scrubbed_snapshot(before));
    assert_eq!(schema_version::require_supported(&db)?, schema_version::CURRENT);
    assert_eq!(db.query_row::<String, _, _>("PRAGMA journal_mode", [], |r| r.get(0))?, "delete");
    assert_eq!(
        db.query_row::<String, _, _>("SELECT content FROM memories", [], |r| r.get(0))?,
        payload(1)?.content
    );
    assert!(backups(&path)?.is_empty());
    quick_check(&db)?;
    Ok(())
}

#[test]
fn detached_wrong_key_preserves_version_and_rows() -> Result<()> {
    let (_temporary, path, store) = fixture()?;
    let keys = SessionKeys::from_urk([25; 32])?;
    insert(&store, &keys, "legacy", &payload(0)?, true, false)?;
    store.connection.execute_batch("PRAGMA user_version=1; PRAGMA wal_checkpoint(TRUNCATE);")?;
    let before = complete(&store.connection)?;
    drop(store);
    for candidate in [SessionKeys::local_only(), SessionKeys::from_urk([26; 32])?] {
        assert!(upgrade_verified_restore_stage(&path, &candidate).is_err());
        let db = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        assert_eq!(schema_version::require_supported(&db)?, 1);
        assert_eq!(complete(&db)?, before);
        assert!(backups(&path)?.is_empty());
    }
    Ok(())
}

#[test]
fn purged_and_already_plaintext_rows_do_not_require_vault() -> Result<()> {
    let (_temporary, path, store) = fixture()?;
    store.connection.execute_batch(
        "INSERT INTO memories(id,ciphertext,purged) VALUES('purged','unreadable',1);
         INSERT INTO memories(id,ciphertext,source_token) VALUES('plain','unreadable','v2:ready');
         INSERT INTO memories(id) VALUES('empty');",
    )?;
    let before = complete(&store.connection)?;
    assert!(!store.has_unmigrated_ciphertext()?);
    assert_eq!(store.migrate_legacy_ciphertext(&SessionKeys::local_only())?, 0);
    assert_eq!(complete(&store.connection)?, before);
    assert!(backups(&path)?.is_empty());
    Ok(())
}

#[test]
fn preexisting_v2_backup_is_reused_for_pending_ciphertext() -> Result<()> {
    let (_temporary, path, store) = fixture()?;
    let keys = SessionKeys::from_urk([27; 32])?;
    insert(&store, &keys, "legacy", &payload(0)?, true, false)?;
    backup_if_missing(&path)?;
    let images = backups(&path)?;
    assert_eq!(images.len(), 1);
    let original = std::fs::read(&images[0])?;
    assert_eq!(store.migrate_legacy_ciphertext(&keys)?, 1);
    assert_eq!(backups(&path)?, images);
    assert_eq!(std::fs::read(&images[0])?, original);
    Ok(())
}

#[test]
fn in_memory_library_backfills_without_a_filesystem_backup() -> Result<()> {
    let connection = Connection::open_in_memory()?;
    super::super::schema::migrate(&connection)?;
    connection.execute_batch(include_str!("sync_schema.sql"))?;
    LocalStore::initialize_sync_schema(&connection)?;
    let store = LocalStore { connection };
    let keys = SessionKeys::from_urk([28; 32])?;
    let mut p = payload(0)?;
    p.kind = " CONTEXT ".into();
    insert(&store, &keys, "legacy", &p, true, false)?;
    let before = protected(&store.connection)?;
    assert_eq!(store.migrate_legacy_ciphertext(&keys)?, 1);
    assert_eq!(protected(&store.connection)?, scrubbed_snapshot(before));
    assert_eq!(store.memory_exact("legacy")?.context("migrated row")?.local_kind, p.kind);
    Ok(())
}

#[test]
fn failed_quick_check_rolls_back_backfill_and_gate() -> Result<()> {
    let (_temporary, path, store) = fixture()?;
    let keys = SessionKeys::from_urk([29; 32])?;
    insert(&store, &keys, "legacy", &payload(1)?, true, false)?;
    backup_if_missing(&path)?;
    store.connection.execute_batch(
        "CREATE TABLE synthetic_integrity(value INTEGER CHECK(value=1));
         PRAGMA ignore_check_constraints=ON;
         INSERT INTO synthetic_integrity VALUES(0);
         PRAGMA ignore_check_constraints=OFF;",
    )?;
    let before = complete(&store.connection)?;
    let error = store.migrate_legacy_ciphertext(&keys).err().context("expected integrity error")?;
    assert!(error.to_string().contains("quick_check"));
    assert_eq!(complete(&store.connection)?, before);
    Ok(())
}

// Only local redundant bytes and matching revision identities may change.
fn scrubbed_snapshot(mut snapshot: Vec<Vec<Vec<Value>>>) -> Vec<Vec<Vec<Value>>> {
    for row in &mut snapshot[0] {
        for col in [2, 3, 4] { row[col] = Value::Text(String::new()); }
    }
    for row in &mut snapshot[1] {
        if let Value::Text(source) = &row[13] { row[13] = Value::Text(crate::compact_source_token(source)); }
    }
    for row in &mut snapshot[3] {
        if let Value::Text(source) = &row[2] { row[2] = Value::Text(crate::compact_source_token(source)); }
    }
    snapshot
}

#[test]
fn migrated_m4_compaction_preserves_live_generations_and_sync_ack() -> Result<()> {
    use crate::transport::protocol::Receipt;
    use respire_core_sdk::profiles::{Selection, ACTIVE_SELECTION_KEY};
    let (_temporary, path, store) = fixture()?;
    let active: Selection = serde_json::from_value(serde_json::json!({
        "model": "m4", "backend": "fixture", "engine": "cpu", "generation": "m4",
        "profile": {
            "id": "m4",
            "embedding": {
                "model_id": "fixture/m4", "revision": "rev1",
                "dimensions": 768, "max_tokens": 512,
                "pooling": "mean", "normalize": true,
                "query_prefix": "", "document_prefix": ""
            }
        },
        "backend_profile": {
            "id": "fixture", "backend": "host_transport",
            "provider": "fixture", "protocol": "openai_embeddings"
        }
    }))?;
    store.meta_set(ACTIVE_SELECTION_KEY, &serde_json::to_string(&active)?)?;
    let active_gen = store.active_generation_key()?;
    let mut pending = active.clone();
    pending.generation = "pending-m4".into();
    store.queue_selection(&pending, "fixture-build")?;
    let keys = SessionKeys::from_urk([31; 32])?;
    for (id, dirty, deleted) in [("live", true, false), ("deleted", false, true),
        ("stale", false, false), ("purged", false, false)] {
        insert(&store, &keys, id, &payload(1)?, dirty, deleted)?;
    }
    // Reproduce an already-migrated database with legacy payload and vector copies.
    let tx = Transaction::new_unchecked(&store.connection, TransactionBehavior::Immediate)?;
    let mut triggers = suspend_triggers(&tx, UPDATE_TRIGGERS)?;
    triggers.extend(suspend_triggers(&tx, &["retrieval_artifact_delete"])?);
    tx.execute("UPDATE memories SET source_token=ciphertext,content='preserved plaintext',
        embedding=zeroblob(524288),purged=(id='purged')", [])?;
    tx.execute("DELETE FROM core_artifacts", [])?;
    for model in [&active_gen, &pending.generation, &"retired-m3".to_owned(), &"retired-m4".to_owned()] {
        tx.execute("INSERT INTO core_artifacts SELECT id,?1,source_token,zeroblob(524288)
            FROM memories WHERE id='live'", [model])?;
    }
    tx.execute("INSERT INTO core_artifacts SELECT id,?1,source_token,X'0102'
        FROM memories WHERE id IN ('deleted','purged')", [&active_gen])?;
    tx.execute("INSERT INTO core_artifacts VALUES('orphan',?1,'v2:missing',X'03')", [&active_gen])?;
    tx.execute("INSERT INTO core_artifacts VALUES('stale',?1,'v2:stale',X'04')", [&active_gen])?;
    // A pending candidate can be incomplete; its stale sources are retained until activation.
    tx.execute("INSERT INTO core_artifacts VALUES('stale',?1,'v2:stale',X'05')", [&pending.generation])?;
    for sql in triggers { tx.execute_batch(&sql)?; }
    tx.commit()?;
    assert!(!store.has_unmigrated_ciphertext()?);
    store.connection.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
    let size_before = std::fs::metadata(&path)?.len();
    let before = protected(&store.connection)?;
    let content = rows(&store.connection, "SELECT id,content,updated_at,dirty,deleted,purged FROM memories ORDER BY id")?;
    let revision = store.memory_revision()?;
    let retrieval = store.retrieval_revision()?;
    let stats = store.compact_plaintext_storage()?;
    assert_eq!(stats.scrubbed_memories, 4);
    assert_eq!(stats.pruned_artifacts, 6);
    assert!(stats.vacuumed);
    assert!(std::fs::metadata(&path)?.len() + 1024 * 1024 < size_before);
    assert_eq!(store.memory_revision()?, revision);
    assert_eq!(store.retrieval_revision()?, retrieval);
    assert_eq!(rows(&store.connection, "SELECT id,content,updated_at,dirty,deleted,purged FROM memories ORDER BY id")?, content);
    let after = protected(&store.connection)?;
    let expected = scrubbed_snapshot(before.clone());
    for index in [0, 1, 2, 4] { assert_eq!(after[index], expected[index]); }
    assert_eq!(rows(&store.connection, "SELECT id FROM memories WHERE ciphertext<>'' OR nonce<>'' OR embedding_enc<>'' OR embedding IS NOT NULL")?, Vec::<Vec<Value>>::new());
    assert_eq!(after[3].len(), 3);
    let token = store.memory_exact("live")?.context("live memory")?.source_token().to_owned();
    assert_eq!(token.len(), 35);
    for model in [&active_gen, &pending.generation] {
        let source: String = store.connection.query_row("SELECT source FROM core_artifacts WHERE memory_id='live' AND model=?1", [model], |r| r.get(0))?;
        assert_eq!(source, token);
    }
    let images = backups(&path)?;
    assert_eq!(images.len(), 1);
    let backup = Connection::open_with_flags(&images[0], OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    assert_eq!(protected(&backup)?, before);
    drop(backup);
    let compacted = complete(&store.connection)?;
    let changes = store.connection.total_changes();
    assert_eq!(store.compact_plaintext_storage()?, CompactionStats::default());
    assert_eq!(store.connection.total_changes(), changes);
    assert_eq!(complete(&store.connection)?, compacted);
    assert_eq!(backups(&path)?, images);
    let sent = store.outgoing_through(store.outgoing_boundary()?)?;
    assert_eq!(sent.len(), 1);
    assert!(!sent[0].blob.ciphertext.is_empty());
    assert!(!sent[0].blob.nonce.is_empty());
    let receipts = [Receipt { op_id: sent[0].op_id.clone(), status: "applied".into(), stored_rev: 1, head_rev: 1 }];
    assert_eq!(store.acknowledge(&sent, &receipts, false)?, 1);
    assert_eq!(store.connection.query_row::<i64, _, _>("SELECT dirty FROM memories WHERE id='live'", [], |r| r.get(0))?, 0);
    assert!(store.witness_verify()?.intact);
    quick_check(&store.connection)?;
    Ok(())
}

#[test]
fn compaction_prunes_stale_ciphertext_artifact_after_newer_edit() -> Result<()> {
    let (_temporary, _path, store) = fixture()?;
    let db = &store.connection;
    db.execute_batch(
        "INSERT INTO memories(id,source_token,ciphertext,purged) VALUES
            ('edited','v2:newer-edit','old-ct',0), ('purged','','discard',1);",
    )?;
    db.execute("INSERT INTO core_artifacts VALUES('edited',?1,'old-ct',X'01')",
        [store.active_generation_key()?])?;

    let stats = store.compact_plaintext_storage()?;
    assert_eq!(stats.scrubbed_memories, 2);
    assert_eq!(stats.pruned_artifacts, 1);
    assert!(rows(db, "SELECT source FROM core_artifacts WHERE memory_id='edited'")?.is_empty());
    assert_eq!(rows(db, "SELECT source_token,ciphertext FROM memories ORDER BY id")?, vec![
        vec![Value::Text("v2:newer-edit".into()), Value::Text(String::new())],
        vec![Value::Text(String::new()), Value::Text(String::new())],
    ]);
    Ok(())
}

#[test]
fn compaction_failure_rolls_back_scrub_prune_and_triggers() -> Result<()> {
    let (_temporary, _path, store) = fixture()?;
    store.connection.execute_batch("INSERT INTO memories(id,source_token,ciphertext) VALUES('plain','v2:ready','redundant');
        CREATE TRIGGER reject_scrub BEFORE UPDATE OF ciphertext ON memories
        BEGIN SELECT RAISE(ABORT,'synthetic scrub failure'); END;")?;
    let before = complete(&store.connection)?;
    assert!(store.compact_plaintext_storage().is_err());
    assert_eq!(complete(&store.connection)?, before);
    Ok(())
}

#[test]
fn legacy_empty_outbox_token_acknowledges_without_requeue_on_reopen() -> Result<()> {
    use crate::transport::protocol::Receipt;
    let (_temporary, path, store) = fixture()?;
    let keys = SessionKeys::from_urk([32; 32])?;
    insert(&store, &keys, "legacy", &payload(1)?, true, false)?;
    store.connection.execute("UPDATE sync_outbox SET source_token='' WHERE id='legacy'", [])?;
    let sent = store.outgoing_through(store.outgoing_boundary()?)?;
    assert_eq!(sent.len(), 1);
    let wire = rows(&store.connection, "SELECT op_id,ciphertext,nonce FROM sync_outbox ORDER BY seq")?;
    assert_eq!(store.migrate_legacy_ciphertext(&keys)?, 1);
    assert_eq!(rows(&store.connection, "SELECT op_id,ciphertext,nonce FROM sync_outbox ORDER BY seq")?, wire);
    let receipt = Receipt { op_id: sent[0].op_id.clone(), status: "applied".into(), stored_rev: 1, head_rev: 1 };
    assert_eq!(store.acknowledge(&sent, &[receipt], false)?, 1);
    assert_eq!(store.connection.query_row::<i64, _, _>("SELECT dirty FROM memories WHERE id='legacy'", [], |r| r.get(0))?, 0);
    drop(store);
    let reopened = LocalStore::open(&path)?;
    assert_eq!(reopened.connection.query_row::<i64, _, _>("SELECT dirty FROM memories WHERE id='legacy'", [], |r| r.get(0))?, 0);
    assert!(reopened.outgoing_through(reopened.outgoing_boundary()?)?.is_empty());
    assert_eq!(reopened.connection.query_row::<i64, _, _>("SELECT count(*) FROM sync_outbox WHERE id='legacy' AND state='pending'", [], |r| r.get(0))?, 0);
    Ok(())
}
