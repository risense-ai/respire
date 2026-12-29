use super::*;
use serde_json::json;

#[test]
fn consuming_projection_preserves_business_fields_and_extensions() -> Result<(), Box<dyn std::error::Error>> {
    let mut source = json!({
        "kind":" Context ", "tags":" z, ,a,z ", "title":"title", "content":"x".repeat(700),
        "user":"author", "computer":"host", "project":"project", "created_at":"created",
        "updated_at":"inner", "emotion":0.375, "parent_id":"parent", "importance":"important",
        "device":"device", "modified_by":"editor", "supersedes":"old", "superseded_by":"next",
        "see_also":["z","a","z"], "extension":{"null":null,"array":[3,1]}
    });
    let payload: PayloadV2 = serde_json::from_value(source.clone())?;
    let entry = payload.into_entry("row".into())?;
    source["id"] = json!("row");
    source["kind"] = json!("Context");
    source["tags"] = json!(["z","a","z"]);
    let expected: MemoryEntry = serde_json::from_value(source)?;
    assert_eq!(serde_json::to_value(entry)?, serde_json::to_value(expected)?);
    Ok(())
}

#[test]
fn contract_kind_rules_preserve_legacy_normalization_and_strict_modern_labels() {
    assert_eq!(Kind::from_payload(" Context ", 0), Ok(Kind::Context));
    assert_eq!(Kind::from_payload("context", 1), Ok(Kind::Context));
    for (kind, contract) in [(" Context ", 1), ("unknown", 0), ("unknown", 1)] {
        assert_eq!(Kind::from_payload(kind, contract), Err("unsupported_metadata: unknown memory kind"));
    }
}
