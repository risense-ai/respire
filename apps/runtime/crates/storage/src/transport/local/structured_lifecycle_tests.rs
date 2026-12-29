#![cfg(test)]

use super::*;
use super::super::store_scope::tests::{fixture, record};
use crate::transport::MemoryTransport;
use serde_json::{json, Value};
const OLD: &str = "2020-01-01T00:00:00.000Z";

fn setup(store: &LocalStore) -> Result<()> {
    store.install_memory_receipt_index()?;
    let tx = store.connection.unchecked_transaction()?;
    super::super::schema::add_memory_entries_view(&tx)?;
    // Candidate due index only; no production DDL or unrelated link/title indexes.
    tx.execute_batch("CREATE INDEX IF NOT EXISTS memory_expiry ON memories(julianday(updated_at)) WHERE deleted=1 AND content IS NOT NULL AND dirty=0;")?;
    tx.commit()?;
    Ok(())
}
fn seed(store: &LocalStore,id: &str) -> Result<LocalRecord> {
    let mut row = record(id)?;
    row.updated_at = OLD.into();
    store.put_record(&row)?;
    Ok(row)
}
fn derivatives(store: &LocalStore,id: &str) -> Result<()> {
    for sql in ["UPDATE memories SET embedding=x'01',recall_count=2 WHERE id=?1",
        "INSERT INTO core_artifacts VALUES(?1,'model','source',x'01')",
        "INSERT INTO memory_chunks VALUES(?1,0,x'01')",
        "INSERT INTO retrieval_generations VALUES(?1,'model','source',x'01',x'02')"] {
        store.connection.execute(sql,[id])?;
    }
    Ok(())
}
fn cleared(store: &LocalStore,id: &str) -> Result<()> {
    assert!(store.read_record(id)?.is_none());
    assert!(store.connection.query_row("SELECT deleted=1 AND content IS NULL AND payload_user IS NULL
        AND payload_updated_at IS NULL AND ciphertext='' AND nonce='' AND embedding_enc='' AND embedding IS NULL
        AND recall_count=0 AND title='' AND content_head='' AND see_also='[]' AND extensions='{}'
        AND source_refs='[]' AND artifact IS NULL AND verification IS NULL AND emotion=-1
        AND NOT EXISTS(SELECT 1 FROM core_artifacts WHERE memory_id=?1)
        AND NOT EXISTS(SELECT 1 FROM memory_chunks WHERE memory_id=?1)
        AND NOT EXISTS(SELECT 1 FROM retrieval_generations WHERE memory_id=?1)
        AND NOT EXISTS(SELECT 1 FROM memory_entries WHERE id=?1)
        AND (SELECT count(*) FROM witness_log WHERE entry_id=?1 AND action='purge')=1
        FROM memories WHERE id=?1",[id],|r|r.get::<_,bool>(0))?);
    assert!(store.witness_verify()?.intact);
    Ok(())
}

#[test]
fn checked_edit_rejects_stale_dependencies_and_rolls_back_compound_edits() -> Result<()> {
    let (_dir, store, scope) = fixture()?;
    store.install_store_scope(&scope, None)?;
    let mut row = seed(&store, "main")?;
    let stale = store.memory_revision()?;
    let other = LocalStore::open_existing(&scope.database)?;
    seed(&other, "dependency")?;
    row.payload.content.push_str("edited tail");
    let error = store.put_record_checked(&row, &stale, &[]).unwrap_err();
    assert!(error.is::<super::super::MemorySourceChanged>());
    let current = store.memory_revision()?;
    let result = store.write_transaction(|| {
        store.put_record_checked(&row, &current, &[])?;
        store.put_record_checked(&row, &current, &[])
    });
    assert!(result.unwrap_err().is::<super::super::MemorySourceChanged>());
    assert_eq!(other.memory_revision()?, current);
    assert_eq!(other.read_record("main")?.unwrap().payload.content, "🌲".repeat(501));
    store.put_record_checked(&row, &current, &[])?;
    assert_eq!(other.read_record("main")?.unwrap().payload.content, row.payload.content);
    assert!(!other.connection.prepare("SELECT 1 FROM sync_outbox")?.exists([])?);
    assert!(store.outgoing()?.is_empty());
    Ok(())
}

#[test]
fn checked_diary_rolls_back_partial_retirement_and_preserves_bound_history() -> Result<()> {
    let (_dir, store, scope) = fixture()?;
    store.install_store_scope(&scope, Some("https://fixture.invalid"))?;
    let mut main = seed(&store, "main")?;
    let duplicate = seed(&store, "duplicate")?;
    let revision = store.memory_revision()?;
    store.connection.execute_batch("CREATE TEMP TABLE original AS SELECT * FROM sync_outbox")?;
    main.payload.content.push_str("merged");
    for bad in ["missing", "main", "duplicate"] {
        let error = store.put_record_checked(&main, &revision, &["duplicate", bad]).unwrap_err();
        assert!(error.is::<super::super::MemorySourceChanged>());
        assert_eq!(store.memory_revision()?, revision);
        assert!(!store.read_record("duplicate")?.unwrap().deleted);
        assert_ne!(store.read_record("main")?.unwrap().payload.content, main.payload.content);
        assert!(!store.connection.prepare("SELECT * FROM sync_outbox EXCEPT SELECT * FROM original")?.exists([])?);
        assert!(!store.connection.prepare("SELECT * FROM original EXCEPT SELECT * FROM sync_outbox")?.exists([])?);
        assert!(store.witness_verify()?.intact);
    }
    store.put_record_checked(&main, &revision, &["duplicate"])?;
    assert!(!store.connection.prepare("SELECT * FROM original EXCEPT SELECT * FROM sync_outbox")?.exists([])?);
    drop(store);
    let store = LocalStore::open_existing(&scope.database)?;
    assert_eq!(store.read_record("main")?.unwrap().payload.content, main.payload.content);
    let retired = store.read_record("duplicate")?.unwrap();
    assert!(retired.deleted);
    assert_eq!(retired.payload.content, duplicate.payload.content);
    assert!(store.connection.query_row(
        "SELECT count(*)=2 AND sum(child.deleted)=1 FROM sync_outbox child
         JOIN sync_outbox parent ON child.parent_op_id=parent.op_id AND child.id=parent.id
         WHERE child.state='unsealed' AND child.local_payload IS NOT NULL",
        [], |row| row.get::<_, bool>(0))?);
    assert!(store.witness_verify()?.intact);
    Ok(())
}

#[test]
fn soft_delete_prefix_restart_restore_preserves_body_and_legacy_tuple() -> Result<()> {
    let (_dir,store,scope)=fixture()?;
    store.install_store_scope(&scope,None)?;
    setup(&store)?;
    let row=seed(&store,"child-long")?;
    store.connection.execute("UPDATE memories SET ciphertext='legacy',nonce='iv',embedding_enc='vector' WHERE id='child-long'",[])?;
    assert!(store.forget("#child")?);
    assert!(!store.forget_memory_exact("child-long")?);
    let deleted=store.read_record("child-long")?.unwrap();
    assert!(deleted.deleted);
    assert_eq!(deleted.payload.content,row.payload.content);
    drop(store);
    let store=LocalStore::open_existing(&scope.database)?;
    let mut restored=store.read_record("child-long")?.unwrap();
    restored.deleted=false;
    store.put_record(&restored)?;
    assert!(store.connection.query_row("SELECT ciphertext='legacy' AND nonce='iv' AND embedding_enc='vector' AND dirty=0 FROM memories WHERE id='child-long'",[],|r|r.get::<_,bool>(0))?);
    seed(&store,"child-other")?;
    assert!(!store.forget("child")?);
    assert!(store.forget_memory_exact("child-long")?);
    Ok(())
}

#[test]
fn manual_purge_twice_redacts_receipts_and_survives_restart() -> Result<()> {
    let (_dir,store,scope)=fixture()?;
    store.install_store_scope(&scope,None)?;
    setup(&store)?;
    let stale=seed(&store,"manual")?;
    store.connection.execute("INSERT INTO review_history(entry_id,record_revision,action,actor,happened_at,reason) VALUES('manual','rev','confirmed','actor',?1,'retained')",[OLD])?;
    store.connection.execute_batch("CREATE TEMP TABLE review_before AS SELECT * FROM review_history; CREATE TEMP TABLE audit_before AS SELECT * FROM entry_audit;")?;
    derivatives(&store,"manual")?;
    let key="v1_memory_receipt_manual";
    let raw=json!({"operation_id":"op","idempotency_key":"key","fingerprint":"hash","memory_id":"manual","item":{"content":"secret"},"snapshot":{"body":"secret"},"parent_id":"parent"});
    store.meta_set(key,&raw.to_string())?;
    store.meta_set("unrelated","not JSON")?;
    assert!(!store.purge_memory_exact("absent")?);
    assert!(store.purge_entry("#manual")?);
    let stamp=store.updated_at_of("manual")?;
    assert!(store.purge_memory_exact("manual")?);
    assert_eq!(store.updated_at_of("manual")?,stamp);
    cleared(&store,"manual")?;
    assert!(store.put_record(&stale).is_err());
    assert!(!store.connection.prepare("SELECT * FROM review_before EXCEPT SELECT * FROM review_history")?.exists([])?);
    assert!(!store.connection.prepare("SELECT * FROM audit_before EXCEPT SELECT * FROM entry_audit")?.exists([])?);
    drop(store);
    let store=LocalStore::open_existing(&scope.database)?;
    cleared(&store,"manual")?;
    let redacted:Value=serde_json::from_str(&store.meta_get(key)?.unwrap())?;
    assert_eq!(redacted,json!({"operation_id":"op","idempotency_key":"key","fingerprint":"hash","memory_id":"manual","purged":true}));
    assert_eq!(store.meta_get("unrelated")?.as_deref(),Some("not JSON"));
    assert!(store.outgoing()?.is_empty());
    Ok(())
}

#[test]
fn bound_dirty_purge_retains_snapshots_and_one_parented_empty_tombstone() -> Result<()> {
    let (_dir,store,scope)=fixture()?;
    setup(&store)?;
    store.install_store_scope(&scope,Some("https://fixture.invalid"))?;
    let mut row=seed(&store,"bound")?;
    row.payload.title="second".into();store.put_record(&row)?;
    let before:Vec<(String,Vec<u8>)>=store.connection.prepare("SELECT op_id,local_payload FROM sync_outbox ORDER BY seq")?.query_map([],|r|Ok((r.get(0)?,r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    assert!(store.purge_memory_exact("bound")?);
    assert!(store.purge_memory_exact("bound")?);
    cleared(&store,"bound")?;
    let after:Vec<(String,Vec<u8>)>=store.connection.prepare("SELECT op_id,local_payload FROM sync_outbox WHERE state='unsealed' ORDER BY seq")?.query_map([],|r|Ok((r.get(0)?,r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    assert_eq!(after,before);
    assert!(store.connection.query_row("SELECT count(*)=3 FROM sync_outbox",[],|r|r.get::<_,bool>(0))?);
    assert!(store.connection.query_row("SELECT deleted=1 AND ciphertext='' AND nonce='' AND local_payload IS NULL AND state='pending' AND parent_op_id=?1 FROM sync_outbox ORDER BY seq DESC LIMIT 1",[&before[1].0],|r|r.get::<_,bool>(0))?);
    Ok(())
}

#[test]
fn remote_and_expiry_share_clean_clearing_rule_and_whole_batch_rollback() -> Result<()> {
    let (_dir,store,scope)=fixture()?;
    store.install_store_scope(&scope,None)?;setup(&store)?;
    for id in ["a","b","remote","active","recent","dirty"] {
        let mut row=seed(&store,id)?;
        row.deleted=id!="active";
        if id=="recent" {row.updated_at=chrono::Utc::now().to_rfc3339();}
        store.put_record(&row)?;derivatives(&store,id)?;
    }
    store.connection.execute("UPDATE memories SET dirty=1 WHERE id='dirty'",[])?;
    assert!(store.purge_content("active").is_err());
    assert!(store.purge_content("dirty").is_err());
    store.purge_content("remote")?;
    assert_eq!(store.updated_at_of("remote")?.as_deref(),Some(OLD));
    cleared(&store,"remote")?;
    store.connection.execute_batch("CREATE TEMP TRIGGER fail_derived BEFORE DELETE ON core_artifacts WHEN OLD.memory_id='b' BEGIN SELECT RAISE(ABORT,'derived failure'); END;")?;
    let witness=store.witness_verify()?.head;
    assert!(store.auto_purge_old(30).is_err());
    assert!(store.read_record("a")?.is_some() && store.read_record("b")?.is_some());
    for id in ["a","b"] {
        for table in ["core_artifacts","memory_chunks","retrieval_generations"] {
            assert!(store.connection.prepare(&format!("SELECT 1 FROM {table} WHERE memory_id=?1"))?.exists([id])?);
        }
    }
    assert_eq!(store.witness_verify()?.head,witness);
    store.connection.execute_batch("DROP TRIGGER fail_derived")?;
    assert_eq!(store.auto_purge_old(30)?,2);
    for id in ["a","b"] {cleared(&store,id)?;assert_eq!(store.updated_at_of(id)?.as_deref(),Some(OLD));}
    for id in ["active","recent","dirty"] {assert!(store.read_record(id)?.is_some());}
    assert!(store.outgoing()?.is_empty());
    assert!(store.auto_purge_old(-1).is_err());
    Ok(())
}

#[test]
fn receipt_cleanup_rolls_back_and_queries_use_fixture_indexes() -> Result<()> {
    let (_dir,store,scope)=fixture()?;
    store.install_store_scope(&scope,None)?;setup(&store)?;seed(&store,"entry")?;
    let raw=json!({"memory_id":"entry","item":{"content":"private"},"idempotency_key":"keep"}).to_string();
    store.meta_set("v1_memory_receipt_rollback",&raw)?;
    store.connection.execute_batch("CREATE TEMP TRIGGER deny_purge BEFORE UPDATE OF content ON memories BEGIN SELECT RAISE(ABORT,'denied'); END;")?;
    assert!(store.purge_memory_exact("entry").is_err());
    assert_eq!(store.meta_get("v1_memory_receipt_rollback")?,Some(raw));
    assert!(store.read_record("entry")?.is_some());
    for (sql,param,index) in [(PURGE_RECEIPTS,"entry","memory_receipt_by_id"),(super::super::entries::DUE_RECORDS,OLD,"memory_expiry")] {
        let plan:String=store.connection.query_row(&format!("EXPLAIN QUERY PLAN {sql}"),[param],|r|r.get(3))?;
        assert!(plan.contains(index),"{plan}");
    }
    Ok(())
}

#[test]
fn missing_and_malformed_handoff_refuse_manual_deletion() -> Result<()> {
    let (_dir,store,scope)=fixture()?;
    let mut row=record("entry")?;
    row.updated_at=OLD.into();
    structured_record::write(&store.connection,&row,Some(false))?;
    for receipt in [None,Some("{"),Some("{}") ] {
        if let Some(value)=receipt {store.meta_set(super::super::store_scope::KEY,value)?;}
        assert!(store.forget_memory_exact("entry").is_err());
        assert!(store.purge_memory_exact("entry").is_err());
        assert!(store.read_record("entry")?.is_some());
    }
    store.connection.execute("DELETE FROM meta WHERE key=?1",[super::super::store_scope::KEY])?;
    store.install_store_scope(&scope,None)?;
    row.deleted=true;store.put_record(&row)?;
    assert!(store.purge_memory_exact("entry")?);
    Ok(())
}

#[test]
fn bound_queue_failure_rolls_back_receipt_body_derivatives_witness_and_history() -> Result<()> {
    let (_dir,store,scope)=fixture()?;
    setup(&store)?;store.install_store_scope(&scope,Some("https://fixture.invalid"))?;
    seed(&store,"entry")?;derivatives(&store,"entry")?;
    let raw=json!({"memory_id":"entry","item":{"content":"private"},"operation_id":"keep"}).to_string();
    store.meta_set("v1_memory_receipt_fail",&raw)?;
    let witness=store.witness_verify()?.head;
    let revision=store.memory_revision()?;
    let original:Vec<u8>=store.connection.query_row("SELECT local_payload FROM sync_outbox",[],|r|r.get(0))?;
    store.connection.execute_batch("CREATE TEMP TABLE audit_original AS SELECT * FROM entry_audit; CREATE TEMP TRIGGER deny_empty AFTER INSERT ON sync_outbox WHEN NEW.local_payload IS NULL BEGIN SELECT RAISE(ABORT,'queue failure'); END;")?;
    assert!(store.purge_memory_exact("entry").is_err());
    assert!(store.read_record("entry")?.is_some());
    assert_eq!(store.meta_get("v1_memory_receipt_fail")?,Some(raw));
    assert_eq!(store.witness_verify()?.head,witness);assert_eq!(store.memory_revision()?,revision);
    assert_eq!(store.connection.query_row("SELECT local_payload FROM sync_outbox",[],|r|r.get::<_,Vec<u8>>(0))?,original);
    assert_eq!(store.connection.query_row("SELECT count(*) FROM sync_outbox",[],|r|r.get::<_,i64>(0))?,1);
    for table in ["core_artifacts","memory_chunks","retrieval_generations"] {
        assert!(store.connection.prepare(&format!("SELECT 1 FROM {table} WHERE memory_id='entry'"))?.exists([])?);
    }
    assert!(!store.connection.prepare("SELECT * FROM audit_original EXCEPT SELECT * FROM entry_audit")?.exists([])?);
    assert!(!store.connection.prepare("SELECT * FROM entry_audit EXCEPT SELECT * FROM audit_original")?.exists([])?);
    Ok(())
}

#[test]
fn sealed_pending_bytes_survive_dirty_manual_purge_and_unbound_dirty_refuses() -> Result<()> {
    let (_dir,store,scope)=fixture()?;setup(&store)?;
    store.install_store_scope(&scope,Some("https://fixture.invalid"))?;
    let mut row=record("sealed")?;row.updated_at=OLD.into();row.payload.unknown_fields.clear();store.put_record(&row)?;
    let keys=crate::SessionKeys::from_urk([31;32])?;
    let seal=store.prepare_outbox_seal(&keys,i64::MAX)?.unwrap();store.commit_outbox_seal(seal)?;
    let before:(String,String,String)=store.connection.query_row("SELECT op_id,ciphertext,nonce FROM sync_outbox",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
    let full_sql="SELECT json_array(seq,op_id,id,base_rev,parent_op_id,user,ciphertext,nonce,embedding_enc,updated_at,deleted,state,hex(local_payload)) FROM sync_outbox WHERE op_id=?1";
    let full_before:String=store.connection.query_row(full_sql,[&before.0],|r|r.get(0))?;
    assert!(store.purge_memory_exact("sealed")?);
    assert_eq!(store.connection.query_row(full_sql,[&before.0],|r|r.get::<_,String>(0))?,full_before);
    let after:(String,String,String)=store.connection.query_row("SELECT op_id,ciphertext,nonce FROM sync_outbox ORDER BY seq LIMIT 1",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
    assert_eq!(after,before);
    assert!(store.connection.query_row("SELECT parent_op_id=?1 AND local_payload IS NULL AND deleted=1 FROM sync_outbox ORDER BY seq DESC LIMIT 1",[&before.0],|r|r.get::<_,bool>(0))?);
    let (_dir,unbound,scope)=fixture()?;unbound.install_store_scope(&scope,None)?;seed(&unbound,"dirty")?;
    unbound.connection.execute("UPDATE memories SET dirty=1 WHERE id='dirty'",[])?;
    assert!(unbound.purge_memory_exact("dirty").is_err());assert!(unbound.read_record("dirty")?.is_some());
    Ok(())
}

#[test]
fn exact_id_precedes_prefix_and_exact_apis_never_resolve_prefixes() -> Result<()> {
    let (_dir,store,scope)=fixture()?;store.install_store_scope(&scope,None)?;
    for id in ["exact","exact-long"] {seed(&store,id)?;}
    assert!(!store.forget_memory_exact("exa")?);assert!(!store.purge_memory_exact("exa")?);
    assert!(store.forget("#exact")?);
    assert!(store.read_record("exact")?.unwrap().deleted);
    assert!(!store.read_record("exact-long")?.unwrap().deleted);
    assert!(!store.forget("exact")?);
    assert!(!store.read_record("exact-long")?.unwrap().deleted);
    Ok(())
}
