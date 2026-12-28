#![cfg(test)]
use super::*;
use crate::MemoryEngine;

#[test]
fn compatibility_export_recovers_complete_opaque_original_without_write_permission() -> Result<()> {
    let keys = SessionKeys::from_urk([19; 32])?;
    let payload: PayloadV2 = serde_json::from_value(json!({
        "kind":"knowledge","memory_contract":1,"summary":null,
        "artifact":{"path":null,"future":{"nested":[null,42,"tail"]}},
        "future":{"null":null,"array":[3,2,3]},"see_also":["b","a","b"],
        "tags":" a, b ,,a ","title":"full original","content":"unicode-\u{03bb}".repeat(700)+"TAIL",
        "user":"inner-owner","computer":"fixture","project":"p","parent_id":"parent",
        "created_at":"created","updated_at":"inner-clock","emotion":0.25,"importance":"trivial"
    }))?;
    let mut blob = StoredMemory::new_pending("entry".into(), "routing-owner".into());
    blob.updated_at = "2026-10-01T00:00:00Z".into();
    blob.deleted = true;
    (blob.nonce, blob.ciphertext) = keys.encrypt_content(&serde_json::to_string(&payload)?)?;
    let description = describe(&keys, &blob)?;
    assert_eq!(
        description["record"],
        json!({"id":blob.id,"user":blob.user,
        "updated_at":blob.updated_at,"deleted":true,"payload":payload})
    );
    assert_eq!(description["entry_unavailable"], true);
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("recovered-original.json");
    std::fs::write(&path, serde_json::to_vec(&description["record"])?)?;
    let recovered: Value = serde_json::from_slice(&std::fs::read(path)?)?;
    let record = respire_protocol::LocalRecord {
        id: recovered["id"].as_str().unwrap().into(),
        user: recovered["user"].as_str().unwrap().into(),
        updated_at: recovered["updated_at"].as_str().unwrap().into(),
        deleted: recovered["deleted"].as_bool().unwrap(),
        payload: serde_json::from_value(recovered["payload"].clone())?,
    };
    assert_eq!(
        serde_json::to_value(&record.payload)?,
        serde_json::to_value(payload)?
    );
    assert!(MemoryEngine::seal_record(&keys, record).is_err());
    let wrong = SessionKeys::from_urk([20; 32])?;
    assert!(describe(&wrong, &blob).is_err());
    Ok(())
}
