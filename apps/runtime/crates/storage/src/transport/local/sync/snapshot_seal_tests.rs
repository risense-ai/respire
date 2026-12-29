#![cfg(test)]

use super::*;
use super::super::tests::fixture;
use respire_protocol::LocalRecord;
use rusqlite::Connection;
use serde_json::json;

fn record(kind: &str) -> Result<LocalRecord> {
    Ok(LocalRecord { id:"entry".into(), user:"route".into(), updated_at:"outer".into(), deleted:false,
        payload:serde_json::from_value(json!({"kind":kind,"title":"title","tags":"a, b",
            "content":"body", "user":"author", "computer":"host", "project":"project",
            "created_at":"created", "updated_at":"inner"}))? })
}

fn pending(store: &LocalStore) -> Result<Vec<(String,String,String,bool)>> {
    let mut query=store.connection.prepare("SELECT op_id,ciphertext,nonce,deleted FROM sync_outbox ORDER BY seq")?;
    let rows=query.query_map([], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

#[test]
fn competing_seals_keep_one_durable_winner_and_exact_snapshot_bytes() -> Result<()> {
    for keys in [SessionKeys::from_legacy_urk([17;32])?,SessionKeys::from_urk([17;32])?] {
        let dir=tempfile::tempdir()?;
        let path=dir.path().join("seal.db");
        let store=fixture(Connection::open(&path)?)?;
        let mut edit=record(" Context ")?;
        edit.payload.see_also=vec!["b".into(),"a".into(),"b".into()];
        store.put_record(&edit)?;
        store.connection.execute("UPDATE memories SET see_also=?1 WHERE id='entry'", [r#"[ "b", "a", "b" ]"#])?;
        edit.deleted=true;
        edit.payload.content="reversible deletion".into();
        store.put_record(&edit)?;
        let raw:Vec<Vec<u8>>={
            let mut q=store.connection.prepare("SELECT local_payload FROM sync_outbox ORDER BY seq")?;
            let rows=q.query_map([],|r|r.get(0))?.collect::<rusqlite::Result<_>>()?;
            rows
        };
        assert!(std::str::from_utf8(&raw[1])?.contains(r#"[ "b", "a", "b" ]"#));
        assert_ne!(serde_json::to_vec(&serde_json::from_slice::<serde_json::Value>(&raw[1])?)?,raw[1]);
        let candidate=store.prepare_outbox_seal(&keys,1)?.unwrap();
        let other=LocalStore::open_existing(&path)?;
        let competitor=other.prepare_outbox_seal(&keys,1)?.unwrap();
        store.commit_outbox_seal(candidate)?;
        let winner=pending(&store)?;
        other.commit_outbox_seal(competitor)?;
        assert_eq!(pending(&other)?,winner);
        assert!(store.prepare_outbox_seal(&keys,1)?.is_none());
        assert!(store.connection.execute("UPDATE sync_outbox SET nonce='changed' WHERE seq=1",[]).is_err());
        store.commit_outbox_seal(store.prepare_outbox_seal(&keys,2)?.unwrap())?;
        let committed=pending(&store)?;
        assert_ne!(committed[0].2,committed[1].2);
        assert!(!committed[0].3 && committed[1].3);
        assert!(store.connection.query_row("SELECT count(local_payload)=0 FROM sync_outbox",[],|r|r.get::<_,bool>(0))?);
        for (row,expected) in committed.iter().zip(&raw) {
            assert_eq!(keys.decrypt_content(&row.1,&row.2)?.as_bytes(),expected);
        }
        drop(other);drop(store);
        let reopened=LocalStore::open_existing(&path)?;
        assert_eq!(pending(&reopened)?,committed);
        assert!(reopened.prepare_outbox_seal(&keys,2)?.is_none());
    }
    Ok(())
}

#[test]
fn invalid_metadata_retains_unsealed_bytes_and_independent_commit_is_required() -> Result<()> {
    let dir=tempfile::tempdir()?;
    let store=fixture(Connection::open(dir.path().join("invalid.db"))?)?;
    let keys=SessionKeys::from_urk([19;32])?;
    let mut edit=record("future")?;
    store.put_record(&edit)?;
    let bytes:Vec<u8>=store.connection.query_row("SELECT local_payload FROM sync_outbox",[],|r|r.get(0))?;
    assert!(store.prepare_outbox_seal(&keys,1).is_err());
    assert_eq!(store.connection.query_row("SELECT local_payload FROM sync_outbox WHERE state='unsealed'",[],|r|r.get::<_,Vec<u8>>(0))?,bytes);
    edit.id="valid".into();edit.payload.kind="context".into();
    store.put_record(&edit)?;
    // The invalid first operation must remain the prefix; it cannot be silently skipped.
    assert!(store.prepare_outbox_seal(&keys,2).is_err());
    let separate=fixture(Connection::open(dir.path().join("separate.db"))?)?;
    separate.put_record(&edit)?;
    let candidate=separate.prepare_outbox_seal(&keys,1)?.unwrap();
    let tx=separate.connection.unchecked_transaction()?;
    assert!(separate.commit_outbox_seal(candidate).is_err());
    tx.rollback()?;
    assert!(separate.prepare_outbox_seal(&keys,1)?.is_some());
    Ok(())
}

#[test]
fn legacy_queue_without_payload_column_is_unchanged() -> Result<()> {
    let dir=tempfile::tempdir()?;
    let store=LocalStore::open(&dir.path().join("legacy.db"))?;
    store.connection.execute("INSERT INTO memories(id,user,ciphertext,nonce,updated_at,dirty) VALUES('legacy','route','old-cipher','old-nonce','time',1)",[])?;
    let original=pending(&store)?;
    let keys=SessionKeys::from_urk([23;32])?;
    assert!(store.prepare_outbox_seal(&keys,i64::MAX)?.is_none());
    assert_eq!(pending(&store)?,original);
    assert!(!store.connection.prepare("SELECT 1 FROM pragma_table_info('sync_outbox') WHERE name='local_payload'")?.exists([])?);
    Ok(())
}
