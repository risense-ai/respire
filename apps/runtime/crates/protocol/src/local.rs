use crate::{Kind, MemoryEntry, PayloadV2};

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

impl Kind {
    pub fn from_payload(value: &str, memory_contract: u8) -> Result<Self, &'static str> {
        let normalized;
        let wire = if memory_contract == 0 {
            normalized = value.trim().to_lowercase();
            normalized.as_str()
        } else {
            value
        };
        Kind::try_from_str(wire).ok_or("unsupported_metadata: unknown memory kind")
    }
}

impl PayloadV2 {
    /// Consume a body for display. Keep raw kind and tags in storage on unrelated edits.
    pub fn into_entry(self, id: String) -> Result<MemoryEntry, &'static str> {
        Ok(MemoryEntry {
            supersedes: self.supersedes,
            superseded_by: self.superseded_by,
            see_also: self.see_also,
            id,
            kind: Kind::from_payload(&self.kind, self.metadata.memory_contract)?,
            tags: self
                .tags
                .split(',')
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(ToOwned::to_owned)
                .collect(),
            title: self.title,
            content: self.content,
            user: self.user,
            computer: self.computer,
            project: self.project,
            created_at: self.created_at,
            updated_at: self.updated_at,
            emotion: self.emotion,
            parent_id: self.parent_id,
            importance: self.importance,
            device: self.device,
            modified_by: self.modified_by,
            metadata: self.metadata,
            unknown_fields: self.unknown_fields,
        })
    }
}

#[cfg(test)]
#[path = "local_projection_tests.rs"]
mod tests;
