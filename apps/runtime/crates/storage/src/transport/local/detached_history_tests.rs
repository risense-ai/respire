use super::*;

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
fn detached_conversion_preserves_historical_receipts_even_without_a_current_row() -> Result<()> {
    let keys = respire_crypto::SessionKeys::from_legacy_urk([42; 32])?;
    let entry: crate::MemoryEntry = serde_json::from_value(serde_json::json!({
        "id":"receipt-history", "kind":"Context", "tags":["old"], "title":"Original",
        "content":"historical body", "user":"original-author", "computer":"original-device",
        "project":"", "created_at":"2026-01-01T00:00:00Z", "updated_at":"2026-01-02T00:00:00Z",
        "emotion":-1, "parent_id":"original-parent", "extension":{"nested":[1,{"keep":true}]}
    }))?;
    let receipt_key = format!("v1_memory_receipt_{:x}", Sha256::digest(b"original-operation"));
    let mapping_key = format!("v1_memory_key_{:x}", Sha256::digest(b"original-key"));
    let wire = crate::MemoryEngine::seal_sync_snapshot(&keys, &entry, "storage-owner")?;
    let original = serde_json::json!({"operation_id":"original-operation", "idempotency_key":"original-key",
        "fingerprint":"original-fingerprint", "outcome":"committed", "memory_id":entry.id,
        "record_revision":"original-revision", "committed_at":"2026-01-03T00:00:00Z",
        "parent_id":entry.parent_id, "snapshot":wire});
    let mut expected = original.clone();
    expected["snapshot"] = serde_json::to_value(&entry)?;
    expected.as_object_mut().context("receipt object missing")?.remove("parent_id");
    for already_plaintext in [false, true] {
        let directory = tempfile::tempdir()?;
        let path = root(&directory)?.join("receipts.db");
        let store = if already_plaintext { LocalStore::open_plaintext(&path)? } else {
            std::fs::write(&path, golden_db()?)?;
            LocalStore::open(&path)?
        };
        store.meta_set(&receipt_key, &serde_json::to_string(&original)?)?;
        store.meta_set(&mapping_key, "original-operation")?;
        let before_rows = rows(&store.connection, "SELECT * FROM memories ORDER BY id")?;
        let before_queue = rows(&store.connection, "SELECT * FROM sync_outbox ORDER BY seq")?;
        drop(store);
        let before = std::fs::read(&path)?;
        assert!(LocalStore::upgrade_plaintext_snapshot(&path,
            &respire_crypto::SessionKeys::from_legacy_urk([9;32])?).is_err());
        assert_eq!(std::fs::read(&path)?, before);
        // A malformed later receipt must also roll back every preceding conversion.
        let mut missing_parent = original.clone();
        missing_parent.as_object_mut().context("receipt object")?.remove("parent_id");
        for invalid in [serde_json::json!({"parent_id":"","snapshot":{}}), missing_parent, serde_json::json!({})] {
            Connection::open(&path)?.execute("INSERT INTO meta(key,value) VALUES('v1_memory_receipt_zzz',?1)",
                [invalid.to_string()])?;
            let invalid_before = std::fs::read(&path)?;
            assert!(LocalStore::upgrade_plaintext_snapshot(&path, &keys).is_err());
            assert_eq!(std::fs::read(&path)?, invalid_before);
            Connection::open(&path)?.execute("DELETE FROM meta WHERE key='v1_memory_receipt_zzz'", [])?;
        }
        LocalStore::upgrade_plaintext_snapshot(&path, &keys)?;
        let store = LocalStore::open_plaintext(&path)?;
        let mut actual: serde_json::Value = serde_json::from_str(&store.meta_get(&receipt_key)?
            .context("historical receipt missing")?)?;
        assert_eq!(actual, expected);
        let replay = LocalStore::take_receipt_entry(&mut actual, |_| anyhow::bail!("converted receipt required keys"))?;
        assert_eq!(serde_json::to_value(replay)?, expected["snapshot"]);
        assert_eq!(store.meta_get(&mapping_key)?.as_deref(), Some("original-operation"));
        assert!(store.entry("receipt-history")?.is_none());
        if already_plaintext {
            assert_eq!(rows(&store.connection, "SELECT * FROM memories ORDER BY id")?, before_rows);
            assert_eq!(rows(&store.connection, "SELECT * FROM sync_outbox ORDER BY seq")?, before_queue);
        }
        let converted = store.meta_get(&receipt_key)?;
        drop(store);
        LocalStore::upgrade_plaintext_snapshot(&path, &keys)?;
        assert_eq!(LocalStore::open_plaintext(&path)?.meta_get(&receipt_key)?, converted);
    }
    Ok(())
}
