#![cfg(test)]

//! Assert captured wire shapes from independently specified authoritative JSON.
use super::*;
use super::super::super::{read, tests::fixture};
use respire_protocol::LocalRecord;
use rusqlite::Connection;

#[test]
fn capture_preserves_raw_nested_shapes_and_extension_values() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("raw-capture.db");
    let store = super::super::tests::fixture(Connection::open(&path)?)?;
    let mut record = LocalRecord {
        id: "raw".into(), user: "route".into(), updated_at: "outer".into(),
        deleted: false, payload: serde_json::from_value(fixture())?,
    };
    store.put_record(&record)?;
    let artifact = r#" {"path":"fixture", "purpose":null,"future":{"key":null}} "#;
    let refs = r#"[ {"id":"ref","revision":"rev","required":false,"future":[null,2]} ]"#;
    let verification = r#"{"record_revision":"rev","claim":"claim","method":"method","confirmed_at":"then","scope":{"project":null,"extra":false},"evidence":[{"kind":"memory","id":"ref","revision":"rev","extra":[1,"1"]}],"confirmed_by":{"kind":"human","id":"actor","event_id":"event","extra":{}},"extra":null}"#;
    let links = r#"[ "b", "a", "b" ]"#;
    let extensions = r#"{"text":"\u03bb","opaque":{ "b" : [1,true], "a":null }}"#;
    store.connection.execute(
        "UPDATE memories SET artifact=?1,source_refs=?2,verification=?3,see_also=?4,extensions=?5 WHERE id='raw'",
        rusqlite::params![artifact,refs,verification,links,extensions],
    )?;
    record = read(&store.connection, "raw")?.unwrap();
    record.payload.title = "edited title".into();
    record.payload.parent_id = "parent".into();
    record.payload.content = "escaped \"quoted\" \\ line\nλ".repeat(100);
    store.put_record(&record)?;
    let bytes: Vec<u8> = store.connection.query_row(
        "SELECT local_payload FROM sync_outbox ORDER BY seq DESC LIMIT 1", [], |row| row.get(0),
    )?;
    let fields: BTreeMap<&str, &RawValue> = serde_json::from_slice(&bytes)?;
    for (field, raw) in [("artifact",artifact),("source_refs",refs),("verification",verification),("see_also",links)] {
        assert_eq!(fields[field].get(), raw.trim(), "raw {field}");
    }
    let unknown: BTreeMap<&str, &RawValue> = serde_json::from_str(extensions)?;
    for name in ["text", "opaque"] {
        assert_eq!(fields[name].get(), unknown[name].get());
    }
    let parsed: PayloadV2 = serde_json::from_slice(&bytes)?;
    assert_eq!(serde_json::to_value(parsed)?, serde_json::to_value(&record.payload)?);
    // Earlier immutable payloads are independent of the later authoritative head.
    let first: Vec<u8> = store.connection.query_row(
        "SELECT local_payload FROM sync_outbox ORDER BY seq LIMIT 1", [], |row| row.get(0),
    )?;
    assert_eq!(serde_json::from_slice::<serde_json::Value>(&first)?, fixture());
    let before: Vec<(String, Vec<u8>)> = store.connection.prepare(
        "SELECT op_id,local_payload FROM sync_outbox ORDER BY seq",
    )?.query_map([], |row| Ok((row.get(0)?,row.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    drop(store);
    // Raw existing-file reopen proves byte retention, without Runtime admission.
    let db = Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let after: Vec<(String, Vec<u8>)> = db.prepare(
        "SELECT op_id,local_payload FROM sync_outbox ORDER BY seq",
    )?.query_map([], |row| Ok((row.get(0)?,row.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    assert_eq!(after, before);
    assert_eq!(after[0].1, first);
    assert_eq!(after[1].1, bytes);
    Ok(())
}

#[test]
fn capture_obeys_codec_omissions_and_canonical_bytes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = super::super::tests::fixture(Connection::open(dir.path().join("canonical.db"))?)?;
    let mut record = LocalRecord {
        id: "minimal".into(), user: "route".into(), updated_at: "outer".into(),
        deleted: false, payload: serde_json::from_value(fixture())?,
    };
    record.payload.metadata = MemoryMeta::default();
    record.payload.see_also.clear();
    record.payload.unknown_fields.clear();
    for extension in [None, Some(serde_json::json!(true))] {
        if let Some(value) = extension {
            record.payload.unknown_fields.insert("opaque".into(), value);
        }
        store.put_record(&record)?;
        store.connection.execute(
            "UPDATE memories SET see_also='[ ]',source_refs='[ ]',extensions=?1 WHERE id='minimal'",
            [if record.payload.unknown_fields.is_empty() { "{ }" } else { "{ \"opaque\" : true }" }],
        )?;
        let bytes = store.capture_payload(&record.id, &record.payload)?;
        assert_eq!(bytes, serde_json::to_vec(&record.payload)?);
        let fields: BTreeMap<&str, &RawValue> = serde_json::from_slice(&bytes)?;
        for name in ["see_also","source_refs","artifact","verification","memory_contract"] {
            assert!(!fields.contains_key(name), "codec omitted {name}");
        }
    }
    Ok(())
}
