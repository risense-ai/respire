#![cfg(test)]

use super::history::{read_source, Version};
use super::*;
use crate::{transport::local::LocalStore, MemoryEngine, SessionKeys};
use serde_json::json;

fn fixture() -> Result<(tempfile::TempDir, LocalStore, SessionKeys)> {
    let dir = tempfile::tempdir()?;
    let store = LocalStore::open(&dir.path().join("fixture.db"))?;
    let keys = SessionKeys::from_urk([8; 32])?;
    for (index, body) in ["original", "replacement"].iter().enumerate() {
        let entry = serde_json::from_value(json!({"id":"entry","kind":"Context","tags":[],
            "title":"test","content":body,"user":"u","computer":"test","project":"sync",
            "created_at":"2026-09-19T00:00:00.001Z","updated_at":format!("2026-09-19T00:00:00.00{index}Z"),
            "emotion":-1.0,"parent_id":"parent"}))?;
        let blob = MemoryEngine::seal_for_indexing(&keys, &entry, "u")?;
        assert!(store.put_inner(&blob, true)?);
        if index == 0 {
            let wire = serde_json::to_string(&blob)?;
            store.connection.execute("INSERT INTO sync_inbox(epoch,rev,id,status,wire) VALUES('old',1,'entry','applied',?1)", [&wire])?;
            store.connection.execute(
                "INSERT INTO sync_remote_heads(id,rev,wire) VALUES('entry',1,?1)",
                [&wire],
            )?;
            store.meta_set(
                "v1_memory_receipt_fixture",
                &json!({"memory_id":"entry","snapshot":blob}).to_string(),
            )?;
        }
    }
    store.connection.execute_batch("
        INSERT INTO sync_inbox(epoch,rev,id,status,wire,decode_error) VALUES('new',1,'opaque','applied','broken','locked');
        INSERT INTO sync_resolutions VALUES('old',1,1,'entry','accept',2,NULL,'now');
        INSERT INTO sync_recovery_intents VALUES('old',1,2,'restore');
        INSERT INTO sync_resolution_outbox VALUES('old',1,'restore',2,'restore');
        INSERT INTO sync_conflict_analysis VALUES('old',1,'edit',2,'reason');
        INSERT INTO sync_base VALUES('entry',2);
        INSERT INTO memory_chunks VALUES('entry',0,x'00ff');
        INSERT INTO core_artifacts VALUES('entry','m','s',x'41');
        INSERT INTO access_grants VALUES('a','label','entry','fixture','now',0);
        INSERT INTO review_history(entry_id,record_revision,action,actor,happened_at) VALUES('entry','r','edit','u','now');
        INSERT INTO query_log(ts_unix,ts,query) VALUES(1,'now','abc');
        INSERT INTO query_feedback VALUES(1,'entry',1,'human',1,1);
        INSERT INTO skill_runs(skill_id,status,ts_unix) VALUES('entry','done',1);
        INSERT INTO recall_pairs VALUES('a','b',1);")?;
    Ok((dir, store, keys))
}

#[test]
fn parity_remainder_keeps_catalog_classification_and_witness_validation() -> Result<()> {
    let (_dir, store, _) = fixture()?;
    let db = &store.connection;
    let mut expected = read(db)?;
    for table in ["memories", "meta", "sync_outbox"] {
        expected.retained.remove(table);
    }
    assert!(read_parity_remainder(db)? == expected);
    for sql in [
        "UPDATE core_artifacts SET artifact=x'42'",
        "UPDATE sync_inbox SET decode_error='changed' WHERE epoch='new'",
        "UPDATE query_log SET query='changed'",
    ] {
        let tx = db.unchecked_transaction()?;
        assert!(tx.execute(sql, [])? > 0);
        assert!(read_parity_remainder(&tx)? != expected, "{sql}");
        tx.rollback()?;
    }
    for sql in [
        "CREATE TABLE retrieval_unknown(id TEXT PRIMARY KEY)",
        "UPDATE witness_log SET hash='broken' WHERE seq=1",
        "DROP TABLE skill_runs",
    ] {
        let tx = db.unchecked_transaction()?;
        tx.execute_batch(sql)?;
        assert!(read_parity_remainder(&tx).is_err(), "{sql}");
        tx.rollback()?;
    }
    assert!(read(db)?.retained.contains_key("memories"));
    assert!(read_parity_remainder(db)? == expected);
    Ok(())
}

#[test]
fn backup_and_keyed_authority_reject_individual_mutations() -> Result<()> {
    let (dir, store, _) = fixture()?;
    let db = &store.connection;
    let source = read(db)?;
    assert_eq!(source.retained.len(), 21);
    let path = dir.path().join("copy.db");
    db.backup(rusqlite::DatabaseName::Main, &path, None)?;
    let copy = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    assert!(source == read(&copy)?);
    for mutation in [
        "UPDATE memory_chunks SET seq=3",
        "UPDATE core_artifacts SET artifact='A'",
        "UPDATE access_grants SET revoked=1",
        "UPDATE review_history SET reason=''",
        "UPDATE query_log SET query='ab',project='c'",
        "UPDATE query_feedback SET good=0",
        "UPDATE skill_runs SET note='changed'",
        "UPDATE entry_audit SET actor='other'",
        "UPDATE recall_pairs SET n=0",
        "UPDATE sqlite_sequence SET seq=99 WHERE name='skill_runs'",
        "UPDATE sync_base SET rev=3",
        "UPDATE sync_inbox SET wire='other' WHERE epoch='new'",
        "UPDATE sync_inbox SET decode_error='' WHERE epoch='new'",
        "UPDATE sync_remote_heads SET rev=2",
        "UPDATE sync_conflict_analysis SET reason='other'",
        "UPDATE sync_recovery_intents SET head_rev=3",
        "UPDATE sync_resolution_outbox SET restore_op_id=NULL",
        "UPDATE sync_resolutions SET seq=3",
        "UPDATE sync_outbox SET parent_op_id=NULL WHERE seq=2",
        "DELETE FROM sync_outbox WHERE seq=2",
        "UPDATE memories SET recall_count=5",
        "DELETE FROM witness_log WHERE seq=2",
        "UPDATE witness_log SET hash='broken' WHERE seq=1",
        "UPDATE meta SET value='lost' WHERE key='v1_memory_receipt_fixture'",
    ] {
        let tx = db.unchecked_transaction()?;
        assert!(tx.execute(mutation, [])? > 0, "{mutation}");
        assert!(verify_retained(&source, &tx, &[]).is_err(), "{mutation}");
        tx.rollback()?;
    }
    assert!(source == read(db)?);
    Ok(())
}

#[test]
fn only_derived_content_can_change_and_unknown_tables_block() -> Result<()> {
    let (_dir, store, _) = fixture()?;
    let db = &store.connection;
    let source = read(db)?;
    let tx = db.unchecked_transaction()?;
    tx.execute_batch("DELETE FROM retrieval_changes; CREATE TABLE diary_sources(id TEXT PRIMARY KEY,source TEXT);
        CREATE TABLE diary_artifacts(id TEXT PRIMARY KEY,source_id TEXT,generation TEXT,artifact BLOB);")?;
    assert!(source != read(&tx)?);
    verify_retained(&source, &tx, &[])?;
    tx.execute_batch("CREATE TABLE snapshot_key_check(singleton INTEGER PRIMARY KEY,nonce TEXT,ciphertext TEXT);")?;
    assert!(verify_retained(&source, &tx, &[]).is_err());
    tx.execute_batch("CREATE TABLE retrieval_unknown(id TEXT PRIMARY KEY)")?;
    assert!(read(&tx).is_err());
    tx.rollback()?;
    for mutation in [
        "INSERT INTO sqlite_sequence(name,seq) VALUES('skill_runs',4)",
        "INSERT INTO meta(key,value) VALUES(NULL,'ambiguous')",
    ] {
        let tx = db.unchecked_transaction()?;
        tx.execute(mutation, [])?;
        assert!(read(&tx).is_err());
        tx.rollback()?;
    }
    db.execute_batch("DROP TABLE skill_runs")?;
    assert!(read(db).is_err());
    Ok(())
}

#[test]
fn offline_versions_use_their_own_payload_and_preserve_opaque_evidence() -> Result<()> {
    let (_dir, store, keys) = fixture()?;
    let db = &store.connection;
    let source = read(db)?;
    let mut bodies = Vec::new();
    let decoded = read_source(db, &keys, |version, payload| {
        let payload = payload.unwrap();
        assert_eq!(payload.parent_id, "parent");
        bodies.push((version, payload.content));
        Ok(())
    })?;
    assert!(source == decoded && source == read(db)?);
    assert_eq!(bodies.len(), 6);
    assert_eq!(
        bodies.iter().filter(|(_, body)| body == "original").count(),
        4
    );
    assert!(bodies.contains(&(Version::Inbox("old".into(), 1), "original".into())));
    assert!(bodies.contains(&(Version::Memory("entry".into()), "replacement".into())));
    for mutation in [
        "UPDATE memories SET nonce='bad'",
        "UPDATE sync_outbox SET ciphertext='bad' WHERE seq=1",
        "UPDATE meta SET value='{}' WHERE key='v1_memory_receipt_fixture'",
        "UPDATE sync_inbox SET decode_error='' WHERE epoch='new'",
    ] {
        let tx = db.unchecked_transaction()?;
        assert!(tx.execute(mutation, [])? > 0);
        assert!(
            read_source(&tx, &keys, |_, _| Ok(())).is_err(),
            "{mutation}"
        );
        tx.rollback()?;
    }
    assert!(source == read(db)?);
    Ok(())
}

#[test]
fn exact_backup_includes_schema_and_version_and_only_new_fields_can_be_exempted() -> Result<()> {
    let (_dir, store, _) = fixture()?;
    let db = &store.connection;
    let source = read(db)?;
    let tx = db.unchecked_transaction()?;
    tx.execute_batch("PRAGMA user_version=2")?;
    assert!(source != read(&tx)?);
    tx.rollback()?;
    let tx = db.unchecked_transaction()?;
    tx.execute_batch("CREATE INDEX fixture_index ON skill_runs(note)")?;
    assert!(source != read(&tx)?);
    tx.execute_batch("ALTER TABLE memories ADD COLUMN content TEXT")?;
    assert!(verify_retained(&source, &tx, &[]).is_err());
    let approved = [("memories", "content")];
    verify_retained(&source, &tx, &approved)?;
    assert!(verify_retained(&source, &tx, &[("memories", "nonce")]).is_err());
    tx.execute_batch("UPDATE memories SET recall_count=44")?;
    assert!(verify_retained(&source, &tx, &approved).is_err());
    tx.rollback()?;
    Ok(())
}

#[test]
fn empty_remote_head_requires_matching_epoch_and_cleared_versions_require_deletion() -> Result<()> {
    let (_dir, store, keys) = fixture()?;
    let db = &store.connection;
    db.execute_batch(
        "UPDATE sync_remote_heads SET wire='';
        UPDATE sync_outbox SET ciphertext='',nonce='',deleted=1 WHERE seq=1",
    )?;
    store.meta_set("sync_v2_epoch", "new")?;
    assert!(read_source(db, &keys, |_, _| Ok(())).is_err());
    store.meta_set("sync_v2_epoch", "old")?;
    let mut cleared = 0;
    read_source(db, &keys, |version, payload| {
        if payload.is_none() {
            assert!(matches!(version, Version::Outgoing(_)));
            cleared += 1;
        }
        Ok(())
    })?;
    assert_eq!(cleared, 1);
    db.execute_batch("UPDATE sync_outbox SET deleted=0 WHERE seq=1")?;
    assert!(read_source(db, &keys, |_, _| Ok(())).is_err());
    Ok(())
}
