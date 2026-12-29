//! Exact REST identities and receipts surround the shared application merge.
use anyhow::{anyhow, Result};
use respire_app::{transport::local::LocalStore, MemoryEntry};
use std::collections::HashMap;

pub(super) fn commit(
    store: &LocalStore,
    entry: &mut MemoryEntry,
    ids: &[String],
    source_revisions: Option<&HashMap<String, String>>,
    explicit_parent: &str,
    inherit_importance: bool,
    metadata: Option<&respire_app::service::MetadataPatch>,
    publish_receipt: impl FnOnce(&MemoryEntry, Option<&str>) -> Result<serde_json::Value>,
) -> Result<serde_json::Value> {
    store.write_transaction(|| {
        for id in ids {
            let source = store.active_memory_exact(id)?
                .ok_or_else(|| anyhow!("missing merge source: {id}"))?;
            if let Some(revisions) = source_revisions {
                let expected = revisions.get(id)
                    .ok_or(respire_app::transport::local::MemorySourceChanged)?;
                anyhow::ensure!(super::super::memory_review_gate::entry_record_revision(&source.entry, &source) == *expected,
                    respire_app::transport::local::MemorySourceChanged);
            }
        }
        if !explicit_parent.is_empty() {
            anyhow::ensure!(store.active_memory_exact(explicit_parent)?.is_some(), "missing merge parent");
        }
        let (_, revision) = respire_app::service::merge_entries_with_metadata_revision(
            store, None, entry, ids, explicit_parent, inherit_importance, metadata,
            |entry, rows, selected| crate::runtime_http::v1::writes::memory_fields::relations::validate(
                entry, rows.iter().filter(|row| !row.memory.deleted && !selected.contains(&row.entry.id))))?;
        publish_receipt(entry, revision.as_deref())
    })
}
