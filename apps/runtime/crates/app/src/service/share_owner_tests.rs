#![cfg(test)]

use super::*;

#[test]
fn share_import_uses_store_owner_despite_foreign_environment_user() -> Result<()> {
    let isolated = crate::test_lock::Isolate::new()?;
    let root = isolated.path().canonicalize()?;
    let ownership = crate::lock::LibraryLock::try_acquire(&root)?;
    let store = create_local_library(&ownership)?;
    let owner = store.local_owner()?;
    let payload: crate::share::SharePayload = serde_json::from_value(serde_json::json!({
        "v":1,"kind":"subtree","items":[{
            "id":"source","kind":"context","title":"owned import",
            "content":"synthetic shared content","importance":"important"
        }]
    }))?;
    let _deferred = crate::core_sdk::defer_indexing();
    let embedder = BgeEmbedder::load()?;
    let previous = std::env::var_os("RSRS_USER");
    std::env::set_var("RSRS_USER", "foreign-environment-user");
    let imported = import_share_payload(&payload, "", true, &embedder);
    match previous {
        Some(value) => std::env::set_var("RSRS_USER", value),
        None => std::env::remove_var("RSRS_USER"),
    }
    assert_eq!(imported?.imported, 1);
    let rows = store.all(false)?;
    assert_eq!(rows.len(), 1);
    let record = store.read_record(&rows[0].id)?.context("imported record missing")?;
    assert_eq!(record.payload.user, owner);
    assert_eq!(record.payload.content, "synthetic shared content");
    assert!(!root.join("session.json").exists());
    assert!(store.outgoing()?.is_empty());
    Ok(())
}
