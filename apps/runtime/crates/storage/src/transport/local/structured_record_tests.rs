#![cfg(test)]

use super::super::{schema, LocalStore};
use super::*;
use serde_json::{json, Value};

fn fixture() -> Value {
    json!({
        "kind":" Future Kind ", "tags":"a, b,,a ", "title":"original", "content":"🌲".repeat(500) + "\u{5c3e}α",
        "user":"author", "updated_at":"inner", "computer":"host", "project":"project",
        "created_at":"", "parent_id":"", "importance":"normal", "device":"first", "modified_by":"last",
        "emotion":0.375, "supersedes":"old", "superseded_by":"next", "see_also":["b","a","b"],
        "memory_contract":1, "summary":"", "valid_until":null, "review_at":"2026-01-01T00:00:00Z",
        "source_refs":[{"id":"ref","revision":"rev","required":false,"future":[null,2]}],
        "artifact":{"path":"fixture","repo":null,"purpose":"","commit":null,"future":{"key":null}},
        "verification":{
            "record_revision":"rev", "claim":"claim", "method":"method", "confirmed_at":"then",
            "scope":{"project":null,"device":null,"version":null,"from":null,"until":null,"extra":false},
            "evidence":[{"kind":"memory","id":"ref","revision":"rev","extra":[1,"1"]}],
            "confirmed_by":{"kind":"human","id":"actor","event_id":"event","extra":{}}, "extra":null
        },
        "future":{"nullable":null,"empty":"","ordered":[true,3,"3",[]]}, "unrecognized":null
    })
}

fn store(db: Connection) -> Result<LocalStore> {
    schema::migrate(&db)?;
    let mut store = LocalStore { connection: db };
    store.meta_set("memory_metadata_v1_enabled", "1")?;
    let tx = store.connection.transaction()?;
    schema::add_structured_columns(&tx)?;
    tx.commit()?;
    Ok(store)
}

#[test]
fn create_edit_reparent_and_reopen() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("structured.db");
    let mut store = store(Connection::open(&path)?)?;
    let mut expected = fixture();
    let mut record = LocalRecord {
        id: "child".into(),
        user: "route".into(),
        updated_at: "wire".into(),
        deleted: false,
        payload: serde_json::from_value(expected.clone())?,
    };
    for step in ["create", "edit", "reparent"] {
        if step == "edit" {
            record.payload.title = "edited".into();
            record.payload.content.push('β');
            expected["title"] = json!("edited");
            expected["content"] = json!("🌲".repeat(500) + "\u{5c3e}αβ");
        }
        if step == "reparent" {
            record.payload.parent_id = "parent".into();
            expected["parent_id"] = json!("parent");
        }
        record.updated_at = step.into();
        let tx = store.connection.transaction()?;
        write(&tx, &record, Some(false))?;
        tx.commit()?;
        let loaded = read(&store.connection, "child")?.unwrap();
        assert_eq!(
            (
                &*loaded.id,
                &*loaded.user,
                &*loaded.updated_at,
                loaded.deleted
            ),
            ("child", "route", step, false)
        );
        assert_eq!(serde_json::to_value(&loaded.payload)?, expected);
        assert!(store.connection.query_row(
            r#"SELECT content=?1 AND content_head=?2 AND kind=' Future Kind ' AND tags='a, b,,a '
                AND user='route' AND payload_user='author' AND updated_at=?3 AND payload_updated_at='inner'
                AND typeof(emotion)='real' AND emotion=0.375 AND see_also='["b","a","b"]'
                AND json_type(artifact,'$.future.key')='null' AND json_type(extensions,'$.title') IS NULL
                AND json_type(extensions,'$.unrecognized')='null' AND summary='' AND valid_until IS NULL
                AND ciphertext='' AND nonce='' AND embedding_enc='' FROM memories WHERE id='child'"#,
            rusqlite::params![expected["content"].as_str(),"🌲".repeat(500),step], |r| r.get::<_,bool>(0))?);
        let tree = store.active_tree_catalog()?;
        assert_eq!(
            tree.links,
            [("child".into(), record.payload.parent_id.clone())]
        );
        assert_eq!(tree.roots.is_empty(), step == "reparent");
        record = loaded;
    }
    drop(store);
    let db = Connection::open(path)?;
    assert_eq!(
        serde_json::to_value(read(&db, "child")?.unwrap().payload)?,
        expected
    );
    Ok(())
}

#[test]
fn conversion_preserves_dirty_evidence_and_local_state() -> Result<()> {
    let mut store = store(Connection::open_in_memory()?)?;
    let tx = store.connection.transaction()?;
    let record = LocalRecord {
        id: "legacy".into(),
        user: "route".into(),
        updated_at: "wire".into(),
        deleted: true,
        payload: serde_json::from_value(json!({
            "kind":"context","tags":"","title":"","content":"body","user":"author","updated_at":"inner",
            "computer":"","project":"","created_at":"","parent_id":"parent","superseded_by":"next","emotion":0.12345679,
            "future":{"key":null}
        }))?,
    };
    assert!(write(&tx, &record, None).is_err());
    tx.execute_batch("INSERT INTO memories(id,user,updated_at,deleted,parent_id,content_head,superseded_by,
        ciphertext,nonce,embedding_enc,embedding,dirty,recall_count)
        VALUES ('legacy','route','wire',1,'parent','body','next','sealed','iv','vector',x'0102',1,7)")?;
    write(&tx, &record, None)?;
    assert!(tx.query_row(
        "SELECT dirty=1 AND superseded_by='next' FROM memories WHERE id='legacy'",
        [],
        |r| r.get::<_, bool>(0)
    )?);
    tx.execute("UPDATE memories SET dirty=0 WHERE id='legacy'", [])?;
    write(&tx, &record, None)?;
    assert!(
        tx.query_row("SELECT dirty=0 FROM memories WHERE id='legacy'", [], |r| {
            r.get::<_, bool>(0)
        })?
    );
    let mut loaded = read(&tx, "legacy")?.unwrap();
    assert!(loaded.deleted);
    assert_eq!(
        loaded.payload.emotion.to_bits(),
        record.payload.emotion.to_bits()
    );
    assert_eq!(
        serde_json::to_value(&loaded.payload)?,
        serde_json::to_value(record.payload)?
    );
    loaded.payload.parent_id.clear();
    write(&tx, &loaded, Some(true))?;
    assert!(tx.query_row("SELECT ciphertext='sealed' AND nonce='iv' AND embedding_enc='vector'
        AND embedding=x'0102' AND dirty=1 AND recall_count=7 AND parent_id='' FROM memories WHERE id='legacy'",
        [], |r| r.get::<_,bool>(0))?);
    Ok(())
}

#[test]
fn malformed_values_are_not_empty_records() -> Result<()> {
    let mut store = store(Connection::open_in_memory()?)?;
    let tx = store.connection.transaction()?;
    tx.execute_batch("INSERT INTO memories(id,deleted,dirty) VALUES ('empty',1,0),('broken',0,0)")?;
    assert!(read(&tx, "empty")?.is_none());
    assert!(read(&tx, "missing")?.is_none());
    assert!(read(&tx, "broken").is_err());
    let mut record = LocalRecord {
        id: "fixture".into(),
        user: String::new(),
        updated_at: String::new(),
        deleted: false,
        payload: serde_json::from_value(fixture())?,
    };
    record.payload.content.clear();
    write(&tx, &record, Some(false))?;
    assert_eq!(read(&tx, "fixture")?.unwrap().payload.content, "");
    record.payload.emotion = f32::NAN;
    assert!(write(&tx, &record, Some(false)).is_err());
    for assignment in [
        "extensions='[]'",
        "see_also='[42]'",
        "verification='{'",
        "emotion=0.1",
        "deleted=2",
        "payload_user=NULL",
        "content=NULL",
        "artifact='null'",
    ] {
        tx.execute_batch(&format!(
            "SAVEPOINT bad; UPDATE memories SET {assignment} WHERE id='fixture'"
        ))?;
        assert!(read(&tx, "fixture").is_err(), "{assignment}");
        tx.execute_batch("ROLLBACK TO bad; RELEASE bad")?;
    }
    Ok(())
}
