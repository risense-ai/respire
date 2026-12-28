#![cfg(test)]
use super::*;
use crate::MemoryEngine;

// Encrypt the source text directly: no PayloadV2/Value round trip before sealing.
const ORIGINAL: &str = r#" {
  "kind" : "knowledge", "memory_contract":1, "summary":null,
  "see_also":[], "supersedes":"", "emotion":0.123456789,
  "artifact":{"path":null,"future":{"nested":[null,42,"tail"]}},
  "future":{"null":null,"array":[3,2,3],"number":1.2300e+04,"zero":-0,
    "duplicate":1,"duplicate":2,"escaped":"\u03bb"},
  "tags":" a, b ,,a ", "title":"full original", "content":"unicode-λ\nTAIL",
  "user":"inner-owner", "computer":"fixture", "project":"p",
  "created_at":"created", "updated_at":"inner-clock"
}
"#;

#[test]
fn compatibility_export_recovers_exact_source_bytes_without_write_permission() -> Result<()> {
    let original = ORIGINAL.replace("TAIL", &("x".repeat(4096) + "TAIL"));
    let keys = SessionKeys::from_urk([19; 32])?;
    let mut blob = StoredMemory::new_pending("entry".into(), "routing-owner".into());
    blob.updated_at = "2026-10-01T00:00:00Z".into();
    blob.deleted = true;
    (blob.nonce, blob.ciphertext) = keys.encrypt_content(&original)?;
    let description = describe(&keys, &blob)?;
    assert_eq!(
        description["record"],
        json!({"id":"entry","user":"routing-owner",
        "updated_at":"2026-10-01T00:00:00Z","deleted":true,"payload_json":original})
    );
    assert_eq!(
        description["record"]["payload_json"]
            .as_str()
            .unwrap()
            .as_bytes(),
        original.as_bytes()
    );
    assert!(description["record"].get("payload").is_none());
    assert_eq!(description["entry_unavailable"], true);
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("recovered-original.json");
    std::fs::write(&path, serde_json::to_vec(&description["record"])?)?;
    drop(description);
    drop(keys);
    drop(blob);
    // Reopen the durable user-owned artifact without a profile, keys or engine.
    let recovered: Value = serde_json::from_slice(&std::fs::read(path)?)?;
    assert_eq!(recovered["id"], "entry");
    assert_eq!(recovered["user"], "routing-owner");
    assert_eq!(recovered["updated_at"], "2026-10-01T00:00:00Z");
    assert_eq!(recovered["deleted"], true);
    let source = recovered["payload_json"].as_str().unwrap();
    assert_eq!(source.as_bytes(), original.as_bytes());
    let record = respire_protocol::LocalRecord {
        id: recovered["id"].as_str().unwrap().into(),
        user: recovered["user"].as_str().unwrap().into(),
        updated_at: recovered["updated_at"].as_str().unwrap().into(),
        deleted: recovered["deleted"].as_bool().unwrap(),
        payload: serde_json::from_str(source)?,
    };
    let keys = SessionKeys::from_urk([19; 32])?;
    assert!(MemoryEngine::seal_record(&keys, record).is_err());
    Ok(())
}

#[test]
fn compatibility_export_keeps_json_even_when_typed_display_cannot_parse() -> Result<()> {
    let keys = SessionKeys::from_urk([19; 32])?;
    for source in [
        r#" {"kind":42,"emotion":"future-type","see_also":null,"content":[]} "#,
        r#" {"kind":"future-kind","memory_contract":"future","future":1e400} "#,
        " [null, 1.2300e+04, -0, {\"future\":true}] ",
        "null",
    ] {
        let mut blob = StoredMemory::new_pending("entry".into(), "routing".into());
        (blob.nonce, blob.ciphertext) = keys.encrypt_content(source)?;
        let out = describe(&keys, &blob)?;
        assert_eq!(
            out["record"]["payload_json"].as_str().unwrap().as_bytes(),
            source.as_bytes()
        );
        assert_eq!(out["entry_unavailable"], true);
        assert!(out.get("entry").is_none());
    }
    Ok(())
}

#[test]
fn compatibility_export_requires_authenticated_syntactic_json() -> Result<()> {
    let keys = SessionKeys::from_urk([19; 32])?;
    let mut blob = StoredMemory::new_pending("entry".into(), "routing".into());
    for source in ["{", "{} trailing", "", "{\"x\":NaN}"] {
        (blob.nonce, blob.ciphertext) = keys.encrypt_content(source)?;
        assert!(describe(&keys, &blob).is_err());
    }
    (blob.nonce, blob.ciphertext) = keys.encrypt_content(ORIGINAL)?;
    let wrong = SessionKeys::from_urk([20; 32])?;
    assert!(describe(&wrong, &blob).is_err());
    Ok(())
}

#[test]
fn compatibility_export_optional_display_does_not_replace_raw_source() -> Result<()> {
    let keys = SessionKeys::from_urk([19; 32])?;
    let source = r#" {"kind":"context","tags":" a, b ","title":"display","content":"body",
      "user":"u","computer":"c","project":"p","created_at":"t","updated_at":"t"} "#;
    let mut blob = StoredMemory::new_pending("entry".into(), "routing".into());
    (blob.nonce, blob.ciphertext) = keys.encrypt_content(source)?;
    let out = describe(&keys, &blob)?;
    assert_eq!(
        out["record"]["payload_json"].as_str().unwrap().as_bytes(),
        source.as_bytes()
    );
    assert_eq!(out["entry"]["title"], "display");
    assert!(out.get("entry_unavailable").is_none());
    assert!(out["record"].get("payload").is_none());
    Ok(())
}
