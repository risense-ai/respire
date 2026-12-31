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

#[test]
fn frozen_v2_images_keep_original_queue_versions() -> Result<()> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use sha2::{Digest, Sha256};
    use std::io::Read;

    for (encoded, digest, expected) in [
        (include_str!("../../../../../../../test-cases/fixtures/db/local-v2-unsealed-purge.db.gz.b64"),
            "5892549fa3dbc3da4d0d38bc33e205d00f187ed8cd74138473819c2fef31cb21", (3, 0, 0)),
        (include_str!("../../../../../../../test-cases/fixtures/db/local-v2-sealed-history.db.gz.b64"),
            "903a6f8695ee3dd3a82ffdfb1b46b5ecc5accd98d8c6a65975ed6bce35dd67be", (4, 3, 3)),
    ] {
        let compressed = STANDARD.decode(encoded.lines().collect::<String>())?;
        let mut image = Vec::new();
        flate2::read::GzDecoder::new(&compressed[..]).read_to_end(&mut image)?;
        assert_eq!(hex::encode(Sha256::digest(&image)), digest);
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("copy.db");
        std::fs::write(&path, &image)?;
        let db = rusqlite::Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        assert_eq!(db.query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0))?, "ok");
        assert_eq!(db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?, 2);
        let counts: (i64, i64, i64) = db.query_row(
            "SELECT count(*),sum(length(ciphertext)>0),sum(length(nonce)>0) FROM sync_outbox",
            [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        assert_eq!(counts, expected);
        drop(db);
        let sealed = counts.1 != 0;
        let keys = respire_crypto::SessionKeys::from_urk([17; 32])?;
        if !sealed {
            let blocked = directory.path().join("blocked.db");
            std::fs::write(&blocked, &image)?;
            Connection::open(&blocked)?.execute_batch("ALTER TABLE sync_outbox ADD COLUMN local_purged TEXT;")?;
            let before = std::fs::read(&blocked)?;
            assert!(LocalStore::upgrade_plaintext_snapshot(&blocked, &keys).is_err());
            assert_eq!(std::fs::read(&blocked)?, before); // The preceding memories ALTER also rolls back.

            let many = directory.path().join("many.db");
            std::fs::write(&many, &image)?;
            Connection::open(&many)?.execute_batch("
                WITH RECURSIVE batch(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM batch WHERE n<513)
                INSERT INTO sync_outbox(seq,op_id,id,user,ciphertext,nonce,updated_at,deleted,entry,extras)
                SELECT -2*n,'copy-'||n,id,user,'','',updated_at,1,entry,extras
                FROM batch JOIN sync_outbox ON seq=3")?;
            LocalStore::upgrade_plaintext_snapshot(&many, &keys)?;
            let ambiguous: i64 = Connection::open(&many)?.query_row(
                "SELECT count(*) FROM sync_outbox WHERE seq<0 AND local_purged IS NULL", [], |row| row.get(0))?;
            assert_eq!(ambiguous, 513);
        }
        for open in [LocalStore::open_plaintext, LocalStore::open_existing, LocalStore::open_read_only] {
            assert!(open(&path).is_err());
            assert_eq!(std::fs::read(&path)?, image);
        }
        let source = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let memories = rows(&source, "SELECT * FROM memories ORDER BY id")?;
        let queue = rows(&source, "SELECT * FROM sync_outbox ORDER BY seq")?;
        let witness = rows(&source, "SELECT * FROM witness_log ORDER BY seq")?;
        drop(source);
        LocalStore::upgrade_plaintext_snapshot(&path, &keys)?;
        let store = LocalStore::open_plaintext(&path)?;
        for (sql, original) in [("SELECT * FROM memories ORDER BY id", &memories),
            ("SELECT * FROM sync_outbox ORDER BY seq", &queue)] {
            let mut converted = rows(&store.connection, sql)?;
            for row in &mut converted { row.pop(); } // Only the new local flag is added.
            assert_eq!(&converted, original);
        }
        assert_eq!(rows(&store.connection, "SELECT * FROM witness_log ORDER BY seq")?, witness);
        let state: (Option<bool>,bool) = store.connection.query_row("SELECT local_purged,deleted FROM memories WHERE id='old-v2-record'", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
        assert_eq!(state, (sealed.then_some(false), !sealed));
        if !sealed { assert_eq!(store.auto_purge_old(0)?, 0); }
        let sent = store.outgoing_through(i64::MAX, Some(&keys))?;
        assert_eq!(sent.len(), if sealed { 4 } else { 2 });
        let reject_restore = |store: &LocalStore| {
            for (op, rev) in [(Some(sent[2].op_id.as_str()), None), (None, Some(1))] {
                let restore = store.restore_sync_version(&keys, op, rev, Some("e"));
                assert!(restore.unwrap_err().to_string().contains("ambiguous"));
            }
        };
        if sealed {
            use crate::transport::protocol::{Change, Page};
            let purge = &sent[2];
            store.meta_set("sync_v2_epoch", "e")?;
            store.apply_page(&keys, &Page {
                epoch: "e".into(), until: 1, cursor: 1, has_more: false, total: 1, alive: 0,
                changes: vec![Change { rev: 1, status: "applied".into(), op_id: Some(purge.op_id.clone()), blob: purge.blob.clone() }],
            }, false)?;
            reject_restore(&store);
            let mut after = rows(&store.connection, "SELECT * FROM sync_outbox ORDER BY seq LIMIT 3")?;
            for row in &mut after { row.pop(); }
            assert_eq!(after, queue[..3]); // Original sealed envelopes and nonces survive byte-for-byte.
        }
        let receipts = sent.iter().enumerate().map(|(index, op)| crate::transport::protocol::Receipt {
            op_id:op.op_id.clone(),status:"applied".into(),stored_rev:index as i64+1,head_rev:index as i64+1,
        }).collect::<Vec<_>>();
        store.acknowledge(&sent, &receipts, false)?;
        if sealed {
            store.maintain_sync_storage()?;
            drop(store);
            let store = LocalStore::open_plaintext(&path)?;
            reject_restore(&store);
            assert_eq!(rows(&store.connection, "SELECT op_id FROM sync_outbox")?.len(), 1);
        } else {
            assert!(store.outgoing_through(i64::MAX, Some(&keys)).unwrap_err().to_string().contains("ambiguous"));
            assert!(store.purge_entry("old-v2-record")?);
            assert!(store.connection.query_row("SELECT local_purged FROM memories WHERE id='old-v2-record'", [], |row| row.get::<_,bool>(0))?);
            assert!(store.outgoing_through(i64::MAX, Some(&keys)).is_err()); // Never infer the old operation from today's purge.
            drop(store);
        }
        LocalStore::upgrade_plaintext_snapshot(&path, &keys)?;
        drop(LocalStore::open_plaintext(&path)?);
    }
    Ok(())
}
