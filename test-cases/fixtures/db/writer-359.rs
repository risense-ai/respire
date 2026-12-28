#![cfg(test)]

// Compile as a test submodule of #359 auth/runtime_library.rs on a disposable checkout.
use super::{LocalStore, RuntimeLibrary, SessionKeys};
use crate::{service, MemoryEngine, MemoryEntry};
use anyhow::Result;
use serde_json::{json, Value};

#[test]
fn writer_359_characterization() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("local.db");
    let store = LocalStore::open(&path)?;
    let keys = SessionKeys::from_urk([42; 32])?;
    let library = RuntimeLibrary(&keys, "fixture", dir.path());
    let mut entry: MemoryEntry = serde_json::from_value(json!({
        "id":"parent", "kind":"Context", "title":"original", "content":"x".repeat(501) + "tail",
        "tags":[], "user":"fixture", "computer":"", "project":"", "emotion":-1,
        "created_at":"2026-01-01T00:00:00Z", "updated_at":"2026-01-01T00:00:00Z",
        "parent_id":"", "see_also":["b","a"]
    }))?;
    let seed = |entry: &MemoryEntry| MemoryEngine::seal_for_indexing(&keys, entry, &entry.user);
    store.put_inner(&seed(&entry)?, false)?;
    entry.id = "child".into();
    let mut row = seed(&entry)?;
    let read = |row: &crate::StoredMemory| -> Result<Value> {
        Ok(serde_json::from_str(
            &keys.decrypt_content(&row.ciphertext, &row.nonce)?,
        )?)
    };
    let mut raw = read(&row)?;
    raw["kind"] = json!(" Context ");
    (row.nonce, row.ciphertext) = keys.encrypt_content(&raw.to_string())?;
    store.put_inner(&row, false)?;
    service::reparent_exact(&keys, &store, &row, "parent")?;
    let moved = read(&store.active_memory_exact("child")?.unwrap())?;
    assert_eq!(moved["kind"], raw["kind"]);
    assert_eq!(moved["parent_id"], "parent");
    library.update_memory_exact(&store, "child", |entry| entry.title = "edited".into())?;
    let edited = read(&store.active_memory_exact("child")?.unwrap())?;
    // The shipped edit normalizes a contract-zero kind. A mixed writer must detect this.
    assert_eq!(edited["kind"], "context");
    assert_eq!(edited["title"], "edited");
    assert_eq!(edited["parent_id"], "parent");
    assert_eq!(edited["content"], raw["content"]);
    assert_eq!(edited["see_also"], raw["see_also"]);

    entry.id = "extension".into();
    let mut future = seed(&entry)?;
    let mut extra = read(&future)?;
    extra["memory_contract"] = json!(1);
    extra["artifact"] = json!({"path":"fixture", "future":{"key":null}});
    (future.nonce, future.ciphertext) = keys.encrypt_content(&extra.to_string())?;
    store.put_inner(&future, false)?;
    let error = library
        .update_memory_exact(&store, "extension", |_| {})
        .unwrap_err();
    assert!(
        error.to_string().contains("unsupported_metadata"),
        "{error}"
    );
    assert!(service::reparent_exact(&keys, &store, &future, "parent").is_err());
    assert_eq!(
        store.active_memory_exact("extension")?.unwrap().ciphertext,
        future.ciphertext
    );
    let pending = store.outgoing()?;
    assert_eq!(pending.len(), 2);
    assert_eq!(pending[1].parent_op_id.as_ref(), Some(&pending[0].op_id));
    drop(store);
    let reopened = LocalStore::open_existing(&path)?;
    assert_eq!(
        serde_json::to_value(reopened.outgoing()?)?,
        serde_json::to_value(pending)?
    );
    Ok(())
}
