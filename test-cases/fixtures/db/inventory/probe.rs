use respire_storage::memory::model::PayloadV2;
use respire_storage::transport::local::LocalStore;
use respire_storage::transport::protocol::PushRequest;
use respire_storage::StoredMemory;
use serde_json::json;
use std::path::PathBuf;

fn main() -> anyhow::Result<()> {
    let root = PathBuf::from(std::env::var("RSRS_DATA_DIR")?);
    let path = root.join("fresh.db");
    anyhow::ensure!(!path.exists());
    LocalStore::open(&root.join("historical.db"))?;
    let store = LocalStore::open(&path)?;
    let mut blob = StoredMemory::new_pending("synthetic".into(), "outer".into());
    blob.updated_at = "2026-01-01T00:00:00Z".into();
    blob.ciphertext = "synthetic-body".into();
    blob.nonce = "synthetic-nonce".into();
    blob.embedding_enc = "legacy-vector".into();
    blob.local_title = "private projection".into();
    blob.local_embedding = Some(vec![1]);
    let memory = &blob;
    let pushes = include!(concat!(env!("CARGO_MANIFEST_DIR"), "/push.rs"));
    std::fs::write(root.join("v1.json"), serde_json::to_vec(&pushes)?)?;
    anyhow::ensure!(store.put_inner(&blob, true)?);
    let mut items = store.outgoing()?;
    anyhow::ensure!(items.len() == 1 && items[0].blob.embedding_enc.is_empty());
    // Repopulate skipped fields to exercise serialization even with hydrated input.
    items[0].blob.local_title = blob.local_title;
    items[0].blob.local_embedding = blob.local_embedding;
    let request = PushRequest {
        epoch: "fixture".into(),
        items,
    };
    std::fs::write(root.join("push.json"), serde_json::to_vec(&request)?)?;

    let mut raw = json!({
        "kind": "Future", "tags": "a, a", "title": "", "content": "x".repeat(501),
        "user": "inner", "computer": "", "project": "", "created_at": "", "updated_at": "inner",
        "see_also": " b,a,,b ", "future": [null, {"empty": ""}]
    });
    let legacy: PayloadV2 = serde_json::from_value(raw.clone())?;
    let encoded = serde_json::to_value(legacy)?;
    assert_eq!(encoded["see_also"], json!(["b", "a", "b"]));
    assert_eq!(encoded["emotion"], -1.0);
    assert_eq!(encoded["importance"], "normal");
    assert!(encoded.get("summary").is_none());
    raw["memory_contract"] = json!(1);
    raw["artifact"] = json!({"path": "", "extension": {"x": null}});
    let typed: PayloadV2 = serde_json::from_value(raw.clone())?;
    let encoded = serde_json::to_value(typed)?;
    assert_eq!(encoded.get("summary"), Some(&serde_json::Value::Null));
    assert_eq!(
        encoded["artifact"]["extension"],
        raw["artifact"]["extension"]
    );
    for field in ["future", "content", "kind", "tags", "user", "updated_at"] {
        assert_eq!(encoded[field], raw[field]);
    }
    raw["content"] = json!(null);
    assert!(serde_json::from_value::<PayloadV2>(raw).is_err());
    Ok(())
}
