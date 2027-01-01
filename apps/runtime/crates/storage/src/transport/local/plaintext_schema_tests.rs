use super::*;
use respire_protocol::{LocalPlaintext, PayloadV2};

fn plaintext(id: &str) -> StoredMemory {
    let mut memory = tests::sample(id);
    memory.ciphertext.clear();
    memory.nonce.clear();
    memory.local_plain = LocalPlaintext {
        has_plaintext: true,
        content: "\u{4e2d}\u{6587}\u{5185}\u{5bb9}".repeat(650),
        emotion: 0.75,
        supersedes: "previous".into(),
        superseded_by: "next".into(),
        see_also: vec!["related".into()],
        unknown_fields: serde_json::from_value(serde_json::json!({"extension": {"value": 42}})).unwrap_or_default(),
        source_token: "v2:initial".into(),
        ..Default::default()
    };
    memory.local_content_head = memory.local_plain.content.chars().take(500).collect();
    memory
}

#[test]
fn stock_readonly_sqlite_reads_full_content_and_extensions() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("plain.db");
    let store = LocalStore::open(&path)?;
    let memory = plaintext("full");
    assert!(store.put(&memory)?);
    let db = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let (content, extra, author, tags): (String, String, String, String) = db.query_row(
        "SELECT content,extra_fields,author,tags FROM memories WHERE id='full'",
        [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    )?;
    assert!(content.chars().count() > 2000);
    assert_eq!(content, memory.local_plain.content);
    assert_eq!(serde_json::from_str::<serde_json::Value>(&extra)?, serde_json::json!({"extension": {"value": 42}}));
    assert_eq!(author, memory.user);
    assert_eq!(tags, memory.local_tags);
    let loaded = store.all(false)?.remove(0);
    assert!(loaded.local_plain.has_plaintext);
    assert_eq!(loaded.local_plain.content, content);
    assert_eq!(loaded.local_plain.unknown_fields, memory.local_plain.unknown_fields);
    assert_eq!(loaded.local_plain.emotion, 0.75);
    assert_eq!(loaded.local_plain.see_also, ["related"]);
    assert_eq!(loaded.local_plain.supersedes, "previous");
    assert_eq!(loaded.local_plain.superseded_by, "next");
    Ok(())
}

#[test]
fn tail_edit_invalidates_artifacts_and_snapshot_revision() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = LocalStore::open(&dir.path().join("tail.db"))?;
    let mut memory = plaintext("tail");
    store.put(&memory)?;
    let generation = store.active_generation_key()?;
    store.connection.execute(
        "INSERT INTO core_artifacts VALUES(?1,?2,?3,X'0102')",
        params![memory.id, generation, memory.source_token()],
    )?;
    assert_eq!(store.light_status_counts(&generation)?.2, 1);
    let revision = store.memory_revision()?;
    let since = store.retrieval_revision()?;
    memory.local_plain.content.push('!');
    memory.local_plain.source_token = "v2:tail-edit".into();
    memory.updated_at = store.edit_stamp(&memory.id)?;
    assert!(store.put_checked(&memory, Some("v2:initial"))?);
    assert_ne!(store.memory_revision()?, revision);
    assert_eq!(store.connection.query_row::<i64, _, _>("SELECT count(*) FROM core_artifacts", [], |row| row.get(0))?, 0);
    assert!(store.put_checked(&memory, Some("v2:initial" )).is_err());
    assert_eq!(store.light_status_counts(&generation)?.2, 0);
    assert_eq!(store.missing_embedding()?.len(), 1);
    let (_, delta, removed) = store.retrieval_delta(Some(since))?;
    assert!(removed.is_empty());
    assert_eq!(delta[0].local_content_head.chars().count(), 500);
    assert_eq!(delta[0].local_plain.content, memory.local_plain.content);
    // A direct SQL body edit must also invalidate a locator, even without a new token.
    store.connection.execute(
        "INSERT INTO core_artifacts VALUES(?1,?2,?3,X'0102')",
        params![memory.id, generation, memory.source_token()],
    )?;
    let revision = store.memory_revision()?;
    store.connection.execute("UPDATE memories SET content=content || '?' WHERE id='tail'", [])?;
    assert_ne!(store.memory_revision()?, revision);
    assert_eq!(store.connection.query_row::<i64, _, _>("SELECT count(*) FROM core_artifacts", [], |row| row.get(0))?, 0);
    Ok(())
}

#[test]
fn soft_delete_retains_plaintext_and_purge_clears_it() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = LocalStore::open(&dir.path().join("purge.db"))?;
    for (id, mode) in [("explicit", 0), ("content", 1), ("automatic", 2)] {
        let memory = plaintext(id);
        store.put(&memory)?;
        assert!(store.forget(id)?);
        let deleted = store.all(true)?.into_iter().find(|row| row.id == id).context("missing soft-deleted row")?;
        assert!(deleted.deleted && !deleted.local_plain.purged);
        assert!(deleted.local_plain.has_plaintext);
        assert_eq!(deleted.local_plain.content, memory.local_plain.content);
        assert_ne!(deleted.source_token(), memory.source_token());
        match mode {
            0 => { assert!(store.purge_entry(id)?); }
            1 => store.purge_content(id)?,
            _ => {
                store.connection.execute("UPDATE memories SET updated_at='2000-01-01' WHERE id=?1", [id])?;
                assert_eq!(store.auto_purge_old(1)?, 1);
                assert_eq!(store.auto_purge_old(1)?, 0);
            }
        }
        let purged = store.all(true)?.into_iter().find(|row| row.id == id).context("missing purged row")?;
        assert!(purged.deleted && purged.local_plain.purged);
        assert!(!purged.local_plain.has_plaintext);
        assert_ne!(purged.source_token(), deleted.source_token());
        assert!(purged.local_plain.content.is_empty());
        assert_eq!(purged.local_plain.emotion, -1.0);
        assert!(purged.local_plain.supersedes.is_empty());
        assert!(purged.local_plain.superseded_by.is_empty());
        assert!(purged.local_plain.see_also.is_empty());
        assert!(purged.local_plain.unknown_fields.is_empty());
        assert!(purged.local_plain.author.is_empty());
        assert!(purged.ciphertext.is_empty() && purged.nonce.is_empty());
    }
    let actions: Vec<String> = store.connection.prepare("SELECT action FROM witness_log WHERE entry_id='explicit' ORDER BY seq")?
        .query_map([], |row| row.get(0))?.collect::<rusqlite::Result<_>>()?;
    assert_eq!(actions, ["create", "tombstone", "purge"]);
    assert!(store.witness_verify()?.intact);
    Ok(())
}

#[test]
fn payload_scalar_round_trips_metadata_and_rejects_invalid_json() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = LocalStore::open(&dir.path().join("payload.db"))?;
    let mut memory = plaintext("payload");
    store.put(&memory)?;
    memory.local_meta.memory_contract = 1;
    memory.local_meta.summary = Some("Scalar metadata round trip".into());
    let sql = "SELECT rsrs_outbox_payload_v2(supersedes,superseded_by,see_also,kind,tags,title,content,author,computer,project,created_at,updated_at,emotion,parent_id,importance,device,modified_by,?1,extra_fields) FROM memories WHERE id='payload'";
    let metadata = serde_json::to_string(&memory.local_meta)?;
    let json: String = store.connection.query_row(sql, [&metadata], |row| row.get(0))?;
    let payload: PayloadV2 = serde_json::from_str(&json)?;
    assert_eq!(json, serde_json::to_string(&memory.to_payload_v2())?);
    assert_eq!(payload.unknown_fields, memory.local_plain.unknown_fields);
    assert_eq!(payload.metadata, memory.local_meta);
    assert!(store.connection.query_row::<String, _, _>(sql, ["{\"memory_contract\":\"invalid\"}"], |row| row.get(0)).is_err());
    store.connection.execute("UPDATE memories SET extra_fields='[]' WHERE id='payload'", [])?;
    assert!(store.connection.query_row::<String, _, _>(sql, [&metadata], |row| row.get(0)).is_err());
    Ok(())
}

#[test]
fn source_joins_support_legacy_fallback_and_plaintext_parent_changes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = LocalStore::open(&dir.path().join("sources.db"))?;
    store.connection.execute(
        "INSERT INTO memories(id,ciphertext) VALUES('legacy','sealed')", [],
    )?;
    let memory = plaintext("plain");
    store.put(&memory)?;
    let generation = store.active_generation_key()?;
    for (id, source) in [("legacy", "sealed"), ("plain", memory.source_token())] {
        store.connection.execute(
            "INSERT INTO core_artifacts VALUES(?1,?2,?3,X'0102')",
            params![id, generation, source],
        )?;
        let loaded = store.active_indexed_memory_exact(id, &generation)?.context("missing active indexed memory")?;
        assert_eq!(loaded.local_artifact, [1, 2]);
    }
    assert_eq!(store.light_status_counts(&generation)?.2, 2);
    assert!(store.missing_embedding()?.is_empty());
    assert!(store.fetch_pending_candidate_batch(&generation, 10)?.is_empty());
    assert!(store.all(false)?.iter().all(|row| row.local_artifact == [1, 2]));
    assert!(store.set_parent("plain", "parent")?);
    let changed = store.memory_exact("plain")?.context("missing reparented memory")?;
    assert_ne!(changed.source_token(), memory.source_token());
    assert_eq!(store.light_status_counts(&generation)?.2, 1);
    assert_eq!(store.missing_embedding()?.len(), 1);
    assert_eq!(store.fetch_pending_candidate_batch(&generation, 10)?[0].id, "plain");
    assert!(store.put_checked(&memory, Some(memory.source_token())).is_err());
    Ok(())
}

#[test]
fn unbackfilled_legacy_ciphertext_stays_encrypted_across_put_reparent_and_forget() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = LocalStore::open(&dir.path().join("legacy-unbackfilled.db"))?;
    let keys = respire_crypto::SessionKeys::from_urk([5; 32])?;
    let mut legacy = StoredMemory::new_pending("legacy-row".into(), "alice".into());
    let payload = serde_json::json!({
        "kind": "context", "tags": "old", "title": "old-title", "content": "secret-legacy-body",
        "user": "alice", "computer": "pc", "project": "p",
        "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z"
    });
    (legacy.nonce, legacy.ciphertext) = keys.encrypt_content(&serde_json::to_string(&payload)?)?;
    legacy.updated_at = "2026-01-01T00:00:00Z".into();
    legacy.local_title = "old-title".into();
    legacy.local_plain.has_plaintext = false;
    assert!(store.put(&legacy)?);
    let read_after_put = store.all(true)?.remove(0);
    assert!(!read_after_put.local_plain.has_plaintext);
    assert!(read_after_put.local_plain.source_token.is_empty());
    assert_eq!(respire_crypto::MemoryEngine::open(&keys, &read_after_put)?.content, "secret-legacy-body");
    assert!(store.set_parent("legacy-row", "parent-id")?);
    let read_after_parent = store.all(true)?.remove(0);
    assert!(!read_after_parent.local_plain.has_plaintext);
    assert!(read_after_parent.local_plain.source_token.is_empty());
    assert_eq!(respire_crypto::MemoryEngine::open(&keys, &read_after_parent)?.content, "secret-legacy-body");
    assert!(store.forget("legacy-row")?);
    let read_after_forget = store.all(true)?.remove(0);
    assert!(read_after_forget.deleted && !read_after_forget.is_purged());
    assert!(!read_after_forget.local_plain.has_plaintext);
    assert!(read_after_forget.local_plain.source_token.is_empty());
    assert_eq!(respire_crypto::MemoryEngine::open(&keys, &read_after_forget)?.content, "secret-legacy-body");
    Ok(())
}
