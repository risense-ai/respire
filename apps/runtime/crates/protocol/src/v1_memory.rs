//! Public V1 item shared by live reads and historical receipt conversion.
use crate::MemoryEntry;
use serde_json::{json, Value};

pub fn item_with_revision(entry: &MemoryEntry, revision: Option<&str>) -> Value {
    let mut value = json!({"id":entry.id, "content":entry.content, "title":entry.title, "tags":entry.tags,
        "category":entry.kind.as_str(), "parent_id":(!entry.parent_id.is_empty()).then_some(&entry.parent_id),
        "created_at":entry.created_at, "updated_at":entry.updated_at,
        "importance":entry.importance, "project":entry.project,
        "supersedes":entry.supersedes, "superseded_by":entry.superseded_by, "see_also":entry.see_also,
        "memory_contract":entry.metadata.memory_contract, "summary":entry.metadata.summary,
        "source_refs":entry.metadata.source_refs, "valid_until":entry.metadata.valid_until});
    if let Some(revision) = revision {
        value["evidence"] = json!({"record_revision": revision});
    }
    value
}
