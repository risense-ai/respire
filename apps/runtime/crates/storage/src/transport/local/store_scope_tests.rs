#![cfg(test)]

//! Storage receipts validate handoff evidence, not the trusted caller of every edit.
//! Runtime/app selection and login fences remain separate future integration.
use super::*;
use respire_protocol::LocalRecord;
use serde_json::{json, Value};

pub(in crate::transport::local) fn fixture() -> Result<(tempfile::TempDir, LocalStore, StoreScope)> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("scope.db");
    let store = LocalStore::open(&path)?;
    store.meta_set("memory_metadata_v1_enabled", "1")?;
    store.install_structured_source()?;
    store.install_structured_capture()?;
    let root = dir.path().canonicalize()?;
    let scope = StoreScope {
        installation: root.clone(), profile: root, database: path.canonicalize()?,
        generation: "generation".into(), space: "space".into(), owner: "owner".into(),
    };
    Ok((dir, store, scope))
}
pub(in crate::transport::local) fn record(id: &str) -> Result<LocalRecord> {
    Ok(LocalRecord {
        id: id.into(), user: "owner".into(), updated_at: "outer".into(), deleted: false,
        payload: serde_json::from_value(json!({"kind":"context","tags":"","computer":"host","project":"project","created_at":"created","title":"first","content":"🌲".repeat(501),
            "user":"author","updated_at":"inner","future":{"nested":[null,2]}}))?,
    })
}
fn queue(store: &LocalStore) -> Result<i64> {
    Ok(store.connection.query_row("SELECT count(*) FROM sync_outbox", [], |r| r.get(0))?)
}

#[test]
fn fresh_handoff_idempotence_unbound_edits_and_binding_capture_latest_once() -> Result<()> {
    let (_dir, store, scope) = fixture()?;
    let mut edit = record("a")?;
    assert!(store.put_record(&edit).is_err());
    store.install_store_scope(&scope, None)?;
    let receipt = store.meta_get(KEY)?;
    store.install_store_scope(&scope, None)?;
    assert_eq!(store.meta_get(KEY)?, receipt);
    store.put_record(&edit)?;
    edit.payload.title = "latest".into();
    store.put_record(&edit)?;
    store.put_record(&record("b")?)?;
    assert_eq!(queue(&store)?, 0);
    assert_eq!(store.read_record("a")?.unwrap().payload.title, "latest");
    let remote = HashSet::from(["a".into()]);
    assert!(store.bind_after_pull(&scope,"owner","https://fixture.invalid",&remote).is_err());
    assert_eq!(queue(&store)?,0);
    assert_eq!(store.meta_get(KEY)?,receipt);
    assert_eq!(store.bind_after_pull(&scope,"owner","https://fixture.invalid",&HashSet::new())?,2);
    assert_eq!(store.bind_after_pull(&scope,"owner","https://fixture.invalid",&HashSet::new())?,0);
    let raw: Vec<u8> = store.connection.query_row("SELECT local_payload FROM sync_outbox WHERE id='a'",[],|r|r.get(0))?;
    assert_eq!(serde_json::from_slice::<Value>(&raw)?["title"],"latest");
    assert!(store.bound_to(&scope,"owner","https://fixture.invalid")?);
    assert!(store.bound_to(&scope,"other","https://fixture.invalid").is_err());
    assert!(store.bind_after_pull(&scope,"owner","https://other.invalid",&HashSet::new()).is_err());
    assert!(store.install_store_scope(&scope,None).is_err());
    edit.payload.title = "bound edit".into();
    store.put_record(&edit)?;
    assert_eq!(queue(&store)?,3);
    Ok(())
}

#[test]
fn second_initial_capture_failure_rolls_back_heads_queue_receipt_and_witness() -> Result<()> {
    let (_dir, store, scope) = fixture()?;
    store.install_store_scope(&scope,None)?;
    store.put_record(&record("a")?)?;
    store.put_record(&record("b")?)?;
    let receipt = store.meta_get(KEY)?;
    let revision = store.memory_revision()?;
    let witness = store.witness_verify()?;
    store.connection.execute_batch("CREATE TEMP TRIGGER abort_second AFTER INSERT ON sync_outbox WHEN NEW.id='b' BEGIN SELECT RAISE(ABORT,'second capture'); END;")?;
    assert!(store.bind_after_pull(&scope,"owner","https://fixture.invalid",&HashSet::new()).is_err());
    assert_eq!(queue(&store)?,0);
    assert_eq!(store.meta_get(KEY)?,receipt);
    assert_eq!(store.memory_revision()?,revision);
    assert_eq!(store.witness_verify()?.head,witness.head);
    assert!(!store.connection.prepare("SELECT 1 FROM memories WHERE dirty<>0")?.exists([])?);
    store.connection.execute_batch("DROP TRIGGER abort_second")?;
    assert_eq!(store.bind_after_pull(&scope,"owner","https://fixture.invalid",&HashSet::new())?,2);
    Ok(())
}

#[test]
fn changed_selection_and_receipt_corruption_fail_closed() -> Result<()> {
    let (_dir, store, scope) = fixture()?;
    store.install_store_scope(&scope,None)?;
    let original = store.meta_get(KEY)?.unwrap();
    assert_eq!(store.verified_store_owner(&scope)?,"owner");
    assert!(store.sync_destination(&scope)?.is_none());
    for field in ["installation","profile","database","owner","generation","space"] {
        let mut changed = serde_json::to_value(&scope)?;
        changed[field] = json!(if matches!(field,"installation"|"profile"|"database") { "/different" } else { "different" });
        let changed: StoreScope = serde_json::from_value(changed)?;
        assert!(store.verified_store_owner(&changed).is_err(),"{field}");
        assert!(store.install_store_scope(&changed,None).is_err(),"{field}");
    }
    for raw in ["{".to_string(),"{}".into(),original.replace("\"destination\":null", "\"extra\":1"),original.replace(&store.library_id()?,"wrong-library")] {
        store.meta_set(KEY,&raw)?;
        assert!(store.capture_required().is_err());
        assert!(store.put_record(&record("blocked")?).is_err());
        assert!(store.install_store_scope(&scope,None).is_err());
    }
    for (field, value) in [("library",json!("")),("destination",json!({"account":"","address":"https://fixture.invalid"})),("destination",json!({"account":"owner","address":" "}))] {
        let mut malformed: Value = serde_json::from_str(&original)?;
        malformed[field] = value;
        store.meta_set(KEY,&serde_json::to_string(&malformed)?)?;
        assert!(store.capture_required().is_err());
        assert!(store.install_store_scope(&scope,None).is_err());
    }
    store.meta_set(KEY,&original)?;
    let copied = tempfile::tempdir()?;
    let copy = copied.path().join("copy.db");
    store.connection.backup(rusqlite::DatabaseName::Main,&copy,None)?;
    let other = LocalStore::open_existing(&copy)?;
    assert!(other.verified_store_owner(&scope).is_err());
    assert!(other.install_store_scope(&scope,None).is_err());
    assert_eq!(queue(&store)?,0);
    Ok(())
}

#[test]
fn incomplete_handoffs_and_legacy_pending_work_are_refused() -> Result<()> {
    let (_dir, store, scope) = fixture()?;
    for field in ["installation","profile","generation","owner","space"] {
        let mut bad = serde_json::to_value(&scope)?;
        bad[field] = json!("");
        assert!(store.install_store_scope(&serde_json::from_value(bad)?,None).is_err());
        assert!(store.meta_get(KEY)?.is_none());
    }
    assert!(store.install_store_scope(&scope,Some(" ")).is_err());
    // Seed preserved legacy pending evidence, without claiming conversion.
    store.connection.execute("INSERT INTO sync_outbox(op_id,id,user,ciphertext,nonce,updated_at,deleted) VALUES('legacy','a','owner','sealed','iv','outer',0)",[])?;
    assert!(store.install_store_scope(&scope,None).is_err());
    assert!(store.meta_get(KEY)?.is_none());
    Ok(())
}

#[test]
fn unbound_write_cannot_replace_dirty_non_device_head() -> Result<()> {
    let (_dir, store, scope) = fixture()?;
    store.install_store_scope(&scope,None)?;
    let mut edit = record("a")?;
    store.put_record(&edit)?;
    store.connection.execute("UPDATE memories SET dirty=1 WHERE id='a'",[])?;
    store.connection.execute("INSERT INTO sync_outbox(op_id,id,user,ciphertext,nonce,updated_at,deleted) VALUES('pending','a','owner','sealed','iv','outer',0)",[])?;
    edit.payload.title = "overwrite".into();
    assert!(store.put_record(&edit).is_err());
    assert_eq!(store.read_record("a")?.unwrap().payload.title,"first");
    assert_eq!(queue(&store)?,1);
    Ok(())
}

#[test]
fn edit_prepared_before_other_connection_binds_joins_initial_capture_parent() -> Result<()> {
    let (_dir, store, scope) = fixture()?;
    store.install_store_scope(&scope,None)?;
    store.put_record(&record("a")?)?;
    let mut prepared = store.read_record("a")?.unwrap();
    prepared.payload.title = "prepared before binding".into();
    let other = LocalStore::open_existing(&scope.database)?;
    assert_eq!(other.bind_after_pull(&scope,"owner","https://fixture.invalid",&HashSet::new())?,1);
    let parent: String = other.connection.query_row("SELECT op_id FROM sync_outbox",[],|r|r.get(0))?;
    store.put_record(&prepared)?;
    assert_eq!(queue(&other)?,2);
    let (actual_parent, raw): (String,Vec<u8>) = other.connection.query_row(
        "SELECT parent_op_id,local_payload FROM sync_outbox ORDER BY seq DESC LIMIT 1",[],|r|Ok((r.get(0)?,r.get(1)?)))?;
    assert_eq!(actual_parent,parent);
    assert_eq!(serde_json::from_slice::<Value>(&raw)?["title"],"prepared before binding");
    assert_eq!(other.bind_after_pull(&scope,"owner","https://fixture.invalid",&HashSet::new())?,0);
    Ok(())
}
