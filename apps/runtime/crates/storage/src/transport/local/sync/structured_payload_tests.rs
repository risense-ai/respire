//! Byte compatibility and isolated capture-phase cost against the original algorithm.
#![cfg(test)]

use super::super::super::{
    read,
    tests::{fixture, store},
    write,
};
use super::*;
use respire_protocol::{LocalRecord, MemoryMeta};
use rusqlite::Connection;
use std::{hint::black_box, time::Instant};

fn rich() -> Result<(LocalStore, LocalRecord)> {
    let store = store(Connection::open_in_memory()?)?;
    let mut payload: PayloadV2 = serde_json::from_value(fixture())?;
    payload.content = "x".repeat(1024 * 1024);
    let record = LocalRecord {
        id: "sample".into(),
        user: "route".into(),
        updated_at: "outer".into(),
        deleted: false,
        payload,
    };
    write(&store.connection, &record, Some(true))?;
    Ok((store, record))
}

fn same(store: &LocalStore, record: &LocalRecord) -> Result<Vec<u8>> {
    let before = reference(store, &record.id, &record.payload)?;
    let after = store.capture_payload(&record.id, &record.payload)?;
    assert!(before == after, "capture bytes changed");
    Ok(after)
}

#[test]
fn rich_capture_matches_original_bytes_and_codec_omissions() -> Result<()> {
    let (store, mut record) = rich()?;
    same(&store, &record)?;
    let artifact = r#" {"path":"fixture", "purpose":null,"future":{"key":null}} "#;
    let verification = r#"{"record_revision":"rev","claim":"claim","method":"method","confirmed_at":"then","scope":{"project":null,"extra":false},"evidence":[{"kind":"memory","id":"ref","revision":"rev","extra":[1,"1"]}],"confirmed_by":{"kind":"human","id":"actor","event_id":"event","extra":{}},"extra":null}"#;
    store.connection.execute("UPDATE memories SET artifact=?1,verification=?2,source_refs=?3,see_also=?4,extensions=?5 WHERE id='sample'", rusqlite::params![artifact, verification,
        r#"[ {"id":"ref","revision":"rev","required":false,"future":[null,2]} ]"#,
        r#"[ "b", "a", "b" ]"#,
        r#"{ "unrecognized":null,"future":{"nullable":null,"empty":"","ordered":[true,3,"3",[]]} }"#])?;
    record = read(&store.connection, "sample")?.unwrap();
    record.payload.title = "title edit".into();
    record.payload.parent_id = "parent".into();
    write(&store.connection, &record, Some(true))?;
    let bytes = same(&store, &record)?;
    let fields: BTreeMap<&str, &RawValue> = serde_json::from_slice(&bytes)?;
    assert_eq!(fields["artifact"].get(), artifact.trim());
    assert_eq!(fields["verification"].get(), verification);
    assert_ne!(
        bytes,
        serde_json::to_vec(&record.payload)?,
        "raw fixture must reject canonical-only capture"
    );
    record.payload.metadata.artifact.as_mut().unwrap().path = Some("edited".into());
    record
        .payload
        .metadata
        .verification
        .as_mut()
        .unwrap()
        .scope
        .version = Some("v2".into());
    write(&store.connection, &record, Some(true))?;
    same(&store, &record)?;
    // Minimal artifact and Scope leaves retain their omitted-versus-null shape.
    record.payload.metadata.artifact = Some(serde_json::from_str(r#"{"path":"fixture"}"#)?);
    record.payload.metadata.verification.as_mut().unwrap().scope = Default::default();
    record.payload.unknown_fields.clear();
    write(&store.connection, &record, Some(true))?;
    store.connection.execute("UPDATE memories SET artifact=?1,verification=json_set(verification,'$.scope',json(?2)) WHERE id='sample'", [r#"{ "path":"fixture" }"#, r#"{"project":null}"#])?;
    record = read(&store.connection, "sample")?.unwrap();
    same(&store, &record)?;
    // Wrapper order/whitespace alone disappears on flattening; per-value escapes
    // and whitespace remain observable and require the borrowed overlay.
    for extensions in [
        r#"{ "opaque": {"a":null,"b":[1,true]}, "text": "plain" }"#,
        r#"{"text":"\u03bb","opaque":{ "b" : [1,true], "a":null }}"#,
    ] {
        store.connection.execute(
            "UPDATE memories SET extensions=?1 WHERE id='sample'",
            [extensions],
        )?;
        record = read(&store.connection, "sample")?.unwrap();
        record.payload.content = "escaped \"quoted\" \\ line\nλ".repeat(100);
        write(&store.connection, &record, Some(true))?;
        let bytes = same(&store, &record)?;
        let fields: BTreeMap<&str, &RawValue> = serde_json::from_slice(&bytes)?;
        let originals: BTreeMap<&str, &RawValue> = serde_json::from_str(extensions)?;
        for name in ["text", "opaque"] {
            assert_eq!(fields[name].get(), originals[name].get());
        }
    }
    record.payload.metadata = MemoryMeta::default();
    record.payload.see_also.clear();
    record.payload.unknown_fields.clear();
    write(&store.connection, &record, Some(true))?;
    store.connection.execute(
        "UPDATE memories SET see_also='[ ]',extensions='{ }',source_refs='[ ]' WHERE id='sample'",
        [],
    )?;
    let bytes = same(&store, &record)?;
    let fields: BTreeMap<&str, &RawValue> = serde_json::from_slice(&bytes)?;
    for name in [
        "see_also",
        "source_refs",
        "artifact",
        "verification",
        "memory_contract",
    ] {
        assert!(!fields.contains_key(name), "codec omitted {name}");
    }
    // A nonempty extension prevents the common fast path, but the codec still
    // omits default metadata and empty links. Irrelevant raw differences must
    // not reorder the root map or materialize omitted fields.
    record
        .payload
        .unknown_fields
        .insert("opaque".into(), serde_json::json!(true));
    write(&store.connection, &record, Some(true))?;
    store.connection.execute(
        "UPDATE memories SET see_also='[ ]',source_refs='[ ]' WHERE id='sample'",
        [],
    )?;
    assert_eq!(same(&store, &record)?, serde_json::to_vec(&record.payload)?);
    Ok(())
}

#[test]
#[ignore = "Opt-in local debug capture-phase sample; not a latency assertion"]
fn sample_canonical_rich_mib_capture_cost() -> Result<()> {
    let (store, mut record) = rich()?;
    let mut specimen: serde_json::Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../test-cases/fixtures/db/rich-read-historical.json"
    )))?;
    fn known(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::Object(fields) => {
                fields.remove("future");
                for child in fields.values_mut() {
                    known(child);
                }
            }
            serde_json::Value::Array(values) => {
                for child in values {
                    known(child);
                }
            }
            _ => {}
        }
    }
    known(&mut specimen["payload"]);
    record.payload = serde_json::from_value(specimen["payload"].take())?;
    record.payload.content = "x".repeat(1024 * 1024);
    record.payload.metadata.validate()?;
    write(&store.connection, &record, Some(true))?;
    store.connection.execute_batch("BEGIN IMMEDIATE")?;
    same(&store, &record)?;
    for _ in 0..4 {
        black_box(reference(&store, &record.id, &record.payload)?);
        black_box(store.capture_payload(&record.id, &record.payload)?);
    }
    let mut baseline = Vec::new();
    let mut candidate = Vec::new();
    for _ in 0..5 {
        let start = Instant::now();
        for _ in 0..32 {
            black_box(reference(&store, &record.id, &record.payload)?);
        }
        baseline.push(start.elapsed().as_micros() / 32);
        let start = Instant::now();
        for _ in 0..32 {
            black_box(store.capture_payload(&record.id, &record.payload)?);
        }
        candidate.push(start.elapsed().as_micros() / 32);
    }
    baseline.sort();
    candidate.sort();
    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "optimized"
    };
    println!("canonical rich 1MiB capture: reference={}us/op candidate={}us/op; 5x32 median, {profile}, in-memory transaction, exact bytes equal", baseline[2], candidate[2]);
    store.connection.execute_batch("ROLLBACK")?;
    Ok(())
}

// Frozen 1067186 algorithm, including the complete-predicate fast path.
fn reference(store: &LocalStore, id: &str, body: &PayloadV2) -> Result<Vec<u8>> {
    // These fields are omitted by the codec, so there is no nested shape to overlay.
    if body.metadata == MemoryMeta::default()
        && body.see_also.is_empty()
        && body.unknown_fields.is_empty()
    {
        return Ok(serde_json::to_vec(body)?);
    }
    // The caller owns the write transaction. This bounded primary-key lookup
    // sees the JSON columns just committed by the shared structured writer.
    let [links, refs, artifact, verification, extensions] =
        super::super::super::nested_json(&store.connection, id)?;
    let meta = &body.metadata;
    let replacements = [
        (
            "see_also",
            super::super::super::unchanged_json(links, &body.see_also)?,
        ),
        (
            "source_refs",
            super::super::super::unchanged_json(refs, &meta.source_refs)?,
        ),
        (
            "artifact",
            super::super::super::unchanged_json(artifact, &meta.artifact)?,
        ),
        (
            "verification",
            super::super::super::unchanged_json(verification, &meta.verification)?,
        ),
    ];
    // Borrow raw slices instead of copying the full content into a Value or
    // boxed RawValue. Only bound capture pays this second serialization pass.
    let encoded = serde_json::to_string(body)?;
    let mut fields: BTreeMap<&str, &RawValue> = serde_json::from_str(&encoded)?;
    let mut replaced = false;
    for (name, text) in &replacements {
        if fields
            .get(name)
            .is_some_and(|value| value.get() != text.trim())
        {
            fields.insert(name, serde_json::from_str(text)?);
            replaced = true;
        }
    }
    if let Some(text) = &extensions {
        let raw: BTreeMap<&str, &RawValue> = serde_json::from_str(text)?;
        for (name, value) in &body.unknown_fields {
            if let Some(original) = raw.get(name.as_str()) {
                if fields
                    .get(name.as_str())
                    .is_some_and(|value| value.get() != original.get())
                    && serde_json::from_str::<serde_json::Value>(original.get())? == *value
                {
                    fields.insert(name, original);
                    replaced = true;
                }
            }
        }
    }
    if replaced {
        Ok(serde_json::to_vec(&fields)?)
    } else {
        // Preserve the existing codec's byte order and reuse its allocation
        // for the overwhelmingly common canonical-column case.
        Ok(encoded.into_bytes())
    }
}
