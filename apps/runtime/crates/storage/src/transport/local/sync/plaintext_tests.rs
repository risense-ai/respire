use super::*;
use crate::transport::MemoryTransport;

fn plain(id: &str, edit: u8) -> StoredMemory {
    let mut b = StoredMemory::new_pending(id.into(), "owner".into());
    b.updated_at = format!("2027-01-01T00:00:00.{edit:03}Z");
    b.local_created_at = "2027-01-01T00:00:00.000Z".into();
    b.local_kind = "Context".into();
    b.local_title = "private title".into();
    b.local_importance = "normal".into();
    b.local_plain = respire_protocol::LocalPlaintext {
        has_plaintext: true, content: format!("private offline edit {edit}"),
        source_token: format!("v2:edit-{edit}"), ..Default::default()
    };
    b
}

fn receipt(op: &Operation) -> Receipt {
    Receipt { op_id: op.op_id.clone(), status: "applied".into(), stored_rev: 1, head_rev: 1 }
}

#[test]
fn offline_snapshots_chain_and_failed_save_rolls_back() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let s = LocalStore::open(&dir.path().join("offline.db"))?;
    for edit in 1..=3 { assert!(s.put(&plain("entry", edit))?); }
    let ops = s.outgoing()?;
    assert_eq!(ops.len(), 3);
    assert!(ops[0].parent_op_id.is_none());
    for i in 1..3 { assert_eq!(ops[i].parent_op_id.as_ref(), Some(&ops[i-1].op_id)); }
    let payloads = s.connection.prepare("SELECT payload_json FROM sync_outbox ORDER BY seq")?
        .query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    for (i, json) in payloads.iter().enumerate() {
        assert_eq!(serde_json::from_str::<serde_json::Value>(json)?["content"], format!("private offline edit {}", i+1));
    }
    s.connection.execute_batch("CREATE TRIGGER fail_capture BEFORE INSERT ON sync_outbox
        BEGIN SELECT RAISE(ABORT,'injected capture failure'); END;")?;
    assert!(s.put(&plain("entry", 4)).is_err());
    assert_eq!(s.outgoing()?.len(), 3);
    assert_eq!(s.all(false)?[0].local_plain.content, "private offline edit 3");
    Ok(())
}

#[test]
fn sealing_is_atomic_keyed_bounded_and_durable() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("retry.db");
    let s = LocalStore::open(&path)?;
    s.put(&plain("entry", 1))?;
    let boundary = s.outgoing_boundary()?;
    s.put(&plain("entry", 2))?;
    assert!(s.seal_outgoing_through(&SessionKeys::local_only(), boundary).is_err());
    assert!(s.outgoing()?[0].blob.ciphertext.is_empty());
    let keys = SessionKeys::from_urk([19; 32])?;
    s.connection.execute_batch("CREATE TRIGGER fail_seal BEFORE UPDATE OF ciphertext ON sync_outbox
        WHEN NEW.seq=2 BEGIN SELECT RAISE(ABORT,'injected seal failure'); END;")?;
    assert!(s.seal_outgoing_through(&keys, i64::MAX).is_err());
    assert!(s.outgoing()?.iter().all(|op| op.blob.ciphertext.is_empty()));
    s.connection.execute_batch("DROP TRIGGER fail_seal")?;
    s.seal_outgoing_through(&keys, boundary)?;
    let first = s.outgoing_through(boundary)?;
    assert_eq!(crate::MemoryEngine::open(&keys, &first[0].blob)?.content, "private offline edit 1");
    assert!(s.outgoing()?[1].blob.ciphertext.is_empty());
    let bytes = serde_json::to_vec(&first)?;
    drop(s);
    let s = LocalStore::open(&path)?;
    s.seal_outgoing_through(&keys, boundary)?;
    assert_eq!(serde_json::to_vec(&s.outgoing_through(boundary)?)?, bytes);
    assert_eq!(s.outgoing()?.len(), 2, "restart must not duplicate captured plaintext versions");
    assert!(s.all(false)?[0].ciphertext.is_empty());
    Ok(())
}

#[test]
fn late_ack_preserves_new_source_even_with_same_timestamp() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let s = LocalStore::open(&dir.path().join("ack.db"))?;
    let keys = SessionKeys::from_urk([20; 32])?;
    s.put(&plain("entry", 1))?;
    s.seal_outgoing_through(&keys, i64::MAX)?;
    let sent = s.outgoing()?;
    // Simulate a same-timestamp source change through the real capture trigger.
    s.connection.execute("UPDATE memories SET content='newer private edit',source_token='v2:newer' WHERE id='entry'", [])?;
    s.acknowledge(&sent, &[receipt(&sent[0])], false)?;
    assert_eq!(s.all_dirty()?.len(), 1);
    s.seal_outgoing_through(&keys, i64::MAX)?;
    let next = s.outgoing()?;
    assert_eq!(next.len(), 1);
    s.acknowledge(&next, &[receipt(&next[0])], false)?;
    assert!(s.all_dirty()?.is_empty());
    Ok(())
}

#[test]
fn purged_tombstone_is_empty_and_acknowledged_without_keys() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let s = LocalStore::open(&dir.path().join("purge.db"))?;
    s.put(&plain("entry", 1))?;
    let keys = SessionKeys::from_urk([21; 32])?;
    s.seal_outgoing_through(&keys, i64::MAX)?;
    let sent = s.outgoing()?;
    s.acknowledge(&sent, &[receipt(&sent[0])], false)?;
    s.connection.execute("UPDATE memories SET purged=1,deleted=1,content='',ciphertext='',nonce='',
        source_token='v2:purge',dirty=1,updated_at='2027-01-01T00:00:00.002Z' WHERE id='entry'", [])?;
    s.seal_outgoing_through(&SessionKeys::local_only(), i64::MAX)?;
    let tomb = s.outgoing()?;
    assert_eq!(tomb.len(), 1);
    assert!(tomb[0].blob.deleted);
    assert!(tomb[0].blob.ciphertext.is_empty());
    assert!(tomb[0].blob.nonce.is_empty());
    let payload: String = s.connection.query_row("SELECT payload_json FROM sync_outbox WHERE op_id=?1",
        [&tomb[0].op_id], |r| r.get(0))?;
    assert!(payload.is_empty());
    s.acknowledge(&tomb, &[receipt(&tomb[0])], false)?;
    assert!(s.all_dirty()?.is_empty());
    Ok(())
}

#[test]
fn reset_and_restore_preserve_unsealed_snapshots() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let s = LocalStore::open(&dir.path().join("history.db"))?;
    s.put(&plain("entry", 1))?;
    s.put(&plain("entry", 2))?;
    let old = s.outgoing()?;
    s.reset_sync_snapshot()?;
    let reset = s.outgoing()?;
    assert_eq!(reset.len(), 2);
    assert_ne!(reset[0].op_id, old[0].op_id);
    assert_eq!(reset[1].parent_op_id.as_ref(), Some(&reset[0].op_id));
    let keys = SessionKeys::local_only();
    s.restore_sync_version(&keys, Some(&old[0].op_id), None, None)?;
    assert_eq!(s.all(false)?[0].local_plain.content, "private offline edit 1");
    let ops = s.outgoing()?;
    assert_eq!(ops.len(), 3);
    let mut restored = ops[2].blob.clone();
    s.hydrate_outbox_snapshot(&ops[2].op_id, &mut restored)?;
    assert_eq!(restored.local_plain.content, "private offline edit 1");
    Ok(())
}

#[test]
fn additive_outbox_upgrade_preserves_legacy_bytes_and_replaces_triggers() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let s = LocalStore::open(&dir.path().join("upgrade.db"))?;
    // Model the previous shipped outbox without changing memories or their data.
    s.connection.execute_batch("DROP TRIGGER sync_capture_insert; DROP TRIGGER sync_capture_update;
        DROP TABLE sync_outbox;
        CREATE TABLE sync_outbox(seq INTEGER PRIMARY KEY AUTOINCREMENT,op_id TEXT NOT NULL UNIQUE,
            id TEXT NOT NULL,base_rev INTEGER,parent_op_id TEXT,user TEXT NOT NULL,ciphertext TEXT NOT NULL,
            nonce TEXT NOT NULL,embedding_enc TEXT NOT NULL DEFAULT '',updated_at TEXT NOT NULL,
            deleted INTEGER NOT NULL,state TEXT NOT NULL DEFAULT 'pending');
        INSERT INTO sync_outbox(op_id,id,user,ciphertext,nonce,updated_at,deleted)
            VALUES('legacy-op','legacy','u','unchanged encrypted bytes','unchanged nonce','2026-01-01T00:00:00.000Z',0);
        CREATE TRIGGER sync_capture_insert AFTER INSERT ON memories WHEN NEW.dirty=1
            BEGIN SELECT 1; END;
        CREATE TRIGGER sync_capture_update AFTER UPDATE ON memories WHEN NEW.dirty=1
            BEGIN SELECT 1; END;")?;
    let tx = Transaction::new_unchecked(&s.connection, TransactionBehavior::Immediate)?;
    LocalStore::initialize_sync_schema(&tx)?;
    tx.commit()?;
    LocalStore::initialize_sync_schema(&s.connection)?;
    let legacy = s.outgoing()?;
    assert_eq!(legacy.len(), 1);
    assert_eq!(legacy[0].op_id, "legacy-op");
    assert_eq!(legacy[0].blob.ciphertext, "unchanged encrypted bytes");
    assert_eq!(legacy[0].blob.nonce, "unchanged nonce");
    for name in ["sync_capture_insert", "sync_capture_update"] {
        let sql: String = s.connection.query_row("SELECT sql FROM sqlite_schema WHERE name=?1", [name], |r| r.get(0))?;
        assert!(sql.contains("payload_json"));
    }
    s.put(&plain("entry", 1))?;
    s.put(&plain("entry", 2))?;
    assert_eq!(s.outgoing()?.len(), 3);
    Ok(())
}

#[test]
fn sealed_diary_working_copy_survives_receipt_pull_and_pruning() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let s = LocalStore::open(&dir.path().join("diary.db"))?;
    let keys = SessionKeys::from_urk([23; 32])?;
    s.begin_sync_epoch("e")?;
    let mut diary = plain("diary", 1);
    diary.local_importance = "trivial".into();
    s.put(&diary)?;
    s.seal_outgoing_through(&keys, i64::MAX)?;
    let ops = s.outgoing()?;
    let mut conflict = receipt(&ops[0]);
    conflict.status = "conflict_saved".into();
    s.acknowledge(&ops, &[conflict], false)?;
    let mut canonical = diary.clone();
    canonical.local_plain.content = "remote canonical diary".into();
    canonical.updated_at = "2027-01-01T00:00:00.002Z".into();
    let (nonce, ciphertext) = keys.encrypt_content(&serde_json::to_string(&canonical.to_payload_v2())?)?;
    canonical.ciphertext = ciphertext;
    canonical.nonce = nonce;
    canonical.local_plain = Default::default();
    let page = Page { epoch: "e".into(), cursor: 2, until: 2, has_more: false, total: 1, alive: 1,
        changes: vec![
            Change { rev: 1, status: "conflict_saved".into(), op_id: Some(ops[0].op_id.clone()), blob: ops[0].blob.clone() },
            Change { rev: 2, status: "applied".into(), op_id: None, blob: canonical },
        ] };
    s.apply_page(&keys, &page, false)?;
    s.maintain_sync_storage()?;
    s.materialize_received(&keys)?;
    assert_eq!(s.all(false)?[0].local_plain.content, diary.local_plain.content);
    assert!(s.sync_history(Some("diary"))?.iter().any(|v| v["op_id"] == ops[0].op_id));
    Ok(())
}
