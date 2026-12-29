#![cfg(test)]

//! SQL/derived-artifact fixtures only; these do not prove Core or recall readiness.
use super::*;
use crate::transport::local::{store_scope::{tests::{fixture,record},StoreScope}, retrieval::record_source};
use rusqlite::{Connection,StatementStatus};
use serde_json::json;
const STAMP:&str="2020-01-01T00:00:00Z";
const RANGE_INDEX:&str="CREATE INDEX retrieval_changes_by_revision ON retrieval_changes(revision,memory_id)";
fn setup()->Result<(tempfile::TempDir,LocalStore,StoreScope)> {
    let (dir,store,scope)=fixture()?;
    store.install_store_scope(&scope,None)?;
    store.connection.execute_batch(RANGE_INDEX)?;
    Ok((dir,store,scope))
}
fn seed(store:&LocalStore,id:&str)->Result<respire_protocol::LocalRecord> {
    let mut row=record(id)?;row.updated_at=STAMP.into();
    row.payload.content="🌲".repeat(500)+"tail λ";
    row.payload.tags="a, b,,a ".into();
    store.put_record(&row)?;Ok(row)
}
fn artifact(store:&LocalStore,id:&str,generation:&str,source:&str,bytes:&[u8])->Result<()> {
    store.connection.execute("INSERT OR REPLACE INTO core_artifacts(memory_id,model,source,artifact) VALUES(?1,?2,?3,?4)",params![id,generation,source,bytes])?;Ok(())
}

#[test]
fn cold_warm_tail_digest_generation_counter_and_compatibility_projection()->Result<()> {
    let (_dir,store,_scope)=setup()?;
    let mut row=seed(&store,"entry")?;seed(&store,"unrelated")?;
    let (revision,cold,removed)=store.resident_delta(None,"fixture")?;
    assert!(removed.is_empty());assert_eq!(cold.len(),2);
    let (memory,entry)=cold.iter().find(|(m,_)|m.id=="entry").unwrap();
    assert_eq!(memory.user,"owner");assert_eq!(entry.user,"author");
    assert_eq!(memory.updated_at,STAMP);assert_eq!(entry.updated_at,"inner");
    assert_eq!(memory.local_content_head,"🌲".repeat(500));assert_eq!(entry.content,row.payload.content);
    assert_eq!(entry.unknown_fields["future"],json!({"nested":[null,2]}));
    let source=record_source(entry)?;
    artifact(&store,"entry","fixture","legacy sealed evidence",b"legacy")?;
    assert!(store.resident_delta(None,"fixture")?.1.iter().find(|(m,_)|m.id=="entry").unwrap().0.local_artifact.is_empty());
    artifact(&store,"entry","fixture",&source,b"derived")?;
    let (indexed,changed,_)=store.resident_delta(Some(revision),"fixture")?;
    assert_eq!(changed.len(),1);assert_eq!(changed[0].0.local_artifact,b"derived");
    assert!(store.resident_delta(None,"different")?.1.iter().all(|(m,_)|m.local_artifact.is_empty()));
    row.payload.content="🌲".repeat(500)+"new tail β";store.put_record(&row)?;
    let (cursor,changed,removed)=store.resident_delta(Some(indexed),"fixture")?;
    assert!(removed.is_empty());assert_eq!(changed.len(),1);assert_eq!(changed[0].1.content,row.payload.content);
    assert_ne!(record_source(&changed[0].1)?,source);assert!(changed[0].0.local_artifact.is_empty());
    assert_eq!(changed[0].0.local_content_head,"🌲".repeat(500));
    store.connection.execute("UPDATE memories SET recall_count=recall_count+1 WHERE id='entry'",[])?;
    assert_eq!(store.retrieval_revision()?,cursor);assert!(store.resident_delta(Some(cursor),"fixture")?.1.is_empty());
    let generation=store.active_generation_key()?;
    let (_,projected,_)=store.retrieval_delta(Some(indexed))?;
    assert_eq!(projected.len(),1);assert_eq!(projected[0].id,"entry");
    artifact(&store,"entry",&generation,&record_source(&changed[0].1)?,b"current")?;
    assert_eq!(store.retrieval_delta(Some(cursor))?.1[0].local_artifact,b"current");
    Ok(())
}

#[test]
fn deletion_purge_restore_and_restart_cursor_keep_full_body()->Result<()> {
    let (_dir,store,scope)=setup()?;let row=seed(&store,"entry")?;
    let cursor=store.resident_delta(None,"fixture")?.0;
    assert!(store.forget_memory_exact("entry")?);
    let (deleted,changed,removed)=store.resident_delta(Some(cursor),"fixture")?;
    assert!(changed.is_empty());assert_eq!(removed,["entry"]);
    let mut restored=store.read_record("entry")?.unwrap();restored.deleted=false;store.put_record(&restored)?;
    let (restored_cursor,changed,_)=store.resident_delta(Some(deleted),"fixture")?;
    assert_eq!(changed[0].1.content,row.payload.content);
    assert!(store.purge_memory_exact("entry")?);
    let (purged,changed,removed)=store.resident_delta(Some(restored_cursor),"fixture")?;
    assert!(changed.is_empty());assert_eq!(removed,["entry"]);
    drop(store);let store=LocalStore::open_existing(&scope.database)?;
    assert!(store.resident_delta(Some(purged),"fixture")?.1.is_empty());
    seed(&store,"new")?;let (_,changed,removed)=store.resident_delta(Some(purged),"fixture")?;
    assert_eq!(changed.len(),1);assert_eq!(changed[0].0.id,"new");assert!(removed.is_empty());
    Ok(())
}

#[test]
fn missing_index_malformed_rows_and_unknown_kind_are_not_silently_dropped()->Result<()> {
    let (_dir,store,_scope)=setup()?;seed(&store,"entry")?;
    store.connection.execute_batch("DROP INDEX retrieval_changes_by_revision")?;
    assert!(store.resident_delta(Some(0),"fixture").is_err());
    store.connection.execute_batch("CREATE INDEX retrieval_changes_by_revision ON retrieval_changes(revision) WHERE revision<0")?;
    assert!(store.resident_delta(Some(0),"fixture").is_err());
    store.connection.execute_batch("DROP INDEX retrieval_changes_by_revision")?;
    store.connection.execute_batch(RANGE_INDEX)?;
    for assignment in ["extensions='['","content=NULL","emotion=0.1","kind='future unsupported'"] {
        store.connection.execute_batch(&format!("SAVEPOINT malformed; UPDATE memories SET {assignment} WHERE id='entry'"))?;
        assert!(store.resident_delta(None,"fixture").is_err(),"{assignment}");
        assert!(store.resident_delta(Some(0),"fixture").is_err(),"{assignment}");
        store.connection.execute_batch("ROLLBACK TO malformed; RELEASE malformed")?;
    }
    Ok(())
}

#[test]
fn hundred_thousand_historical_changes_warm_seek_has_no_fullscan_steps()->Result<()> {
    let (_dir,store,_scope)=setup()?;
    store.connection.execute_batch("WITH RECURSIVE ids(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM ids WHERE n<100000) INSERT INTO retrieval_changes SELECT 'history-'||n,n FROM ids; UPDATE retrieval_revision SET revision=100000 WHERE singleton=1;")?;
    let mut query=store.connection.prepare(CHANGED_IDS)?;
    let rows=query.query_map([99999],|r|r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    assert_eq!(rows,["history-100000"]);assert_eq!(query.get_status(StatementStatus::FullscanStep),0);
    let (revision,changed,removed)=store.resident_delta(Some(99999),"fixture")?;
    assert_eq!(revision,100000);assert!(changed.is_empty());assert_eq!(removed,["history-100000"]);
    Ok(())
}

// Trigger a real second connection's commit after the reader has fetched its
// source row, immediately before its artifact query. No production hook exists.
static WAL_JOB:std::sync::Mutex<Option<(std::path::PathBuf,String,String)>>=std::sync::Mutex::new(None);
static WAL_RESULT:std::sync::Mutex<Option<std::result::Result<(),String>>>=std::sync::Mutex::new(None);
fn writer_between_source_and_artifact(sql:&str) {
    if !sql.starts_with("SELECT artifact FROM core_artifacts") {return;}
    let job=WAL_JOB.lock().unwrap().take();
    if let Some((path,content,digest))=job {
        let result=(||->Result<()> {
            let mut db=Connection::open(path)?;
            crate::transport::local::register_witness_functions(&db)?;
            let tx=db.transaction()?;
            tx.execute("UPDATE memories SET content=?1 WHERE id='entry'",[content])?;
            tx.execute("UPDATE core_artifacts SET source=?1,artifact=x'02' WHERE memory_id='entry' AND model='fixture'",[digest])?;
            tx.commit()?;Ok(())
        })();
        *WAL_RESULT.lock().unwrap()=Some(result.map_err(|e|e.to_string()));
    }
}

#[test]
fn revision_body_and_artifact_share_one_wal_snapshot_during_other_connection_commit()->Result<()> {
    let (_dir,mut store,scope)=setup()?;let original=seed(&store,"entry")?;
    let (_,rows,_)=store.resident_delta(None,"fixture")?;
    artifact(&store,"entry","fixture",&record_source(&rows[0].1)?,&[1])?;
    let before=store.retrieval_revision()?;
    let mut newer=rows[0].1.clone();newer.content="🌲".repeat(500)+"concurrent tail";
    *WAL_JOB.lock().unwrap()=Some((scope.database.clone(),newer.content.clone(),record_source(&newer)?));
    *WAL_RESULT.lock().unwrap()=None;
    store.connection.trace(Some(writer_between_source_and_artifact));
    let snapshot=store.resident_delta(None,"fixture");
    store.connection.trace(None);
    let (revision,rows,removed)=snapshot?;
    assert_eq!(WAL_RESULT.lock().unwrap().take(),Some(Ok(())));
    assert_eq!(revision,before);assert!(removed.is_empty());
    assert_eq!(rows[0].1.content,original.payload.content);assert_eq!(rows[0].0.local_artifact,[1]);
    let (revision,rows,removed)=store.resident_delta(Some(before),"fixture")?;
    assert!(revision>before);assert!(removed.is_empty());
    assert_eq!(rows[0].1.content,newer.content);assert_eq!(rows[0].0.local_artifact,[2]);
    Ok(())
}
