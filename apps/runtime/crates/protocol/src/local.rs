use crate::{MemoryEntry, PayloadV2};

/// A local row with a body, including a restorable soft deletion. Keep the
/// routing identity and clock separate from the author's payload values.
/// Bodyless tombstones have no record to decode or seal.
///
/// A local record has no wire serializer.
/// ```compile_fail,E0277
/// fn upload(row: &respire_protocol::LocalRecord) {
///     let _ = serde_json::to_value(row);
/// }
/// ```
pub struct LocalRecord {
    pub id: String,
    pub user: String,
    pub updated_at: String,
    pub deleted: bool,
    pub payload: PayloadV2,
}

impl LocalRecord {
    /// Construct a new version from a business entry. For an existing raw
    /// payload, edit the affected fields in place to preserve wire spelling.
    pub fn from_entry(entry: &MemoryEntry, user: &str) -> Self {
        let payload = PayloadV2 {
            supersedes: entry.supersedes.clone(),
            superseded_by: entry.superseded_by.clone(),
            see_also: entry.see_also.clone(),
            kind: entry.kind.as_str().to_owned(),
            tags: entry.tags.join(","),
            title: entry.title.clone(),
            content: entry.content.clone(),
            user: entry.user.clone(),
            computer: entry.computer.clone(),
            project: entry.project.clone(),
            created_at: entry.created_at.clone(),
            updated_at: entry.updated_at.clone(),
            emotion: entry.emotion,
            parent_id: entry.parent_id.clone(),
            importance: entry.importance.clone(),
            device: entry.device.clone(),
            modified_by: entry.modified_by.clone(),
            metadata: entry.metadata.clone(),
            unknown_fields: entry.unknown_fields.clone(),
        };
        Self {
            id: entry.id.clone(),
            user: user.to_owned(),
            updated_at: entry.updated_at.clone(),
            deleted: false,
            payload,
        }
    }
}
