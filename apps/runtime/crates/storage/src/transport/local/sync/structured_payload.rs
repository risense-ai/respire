//! Capture nested shapes from the same authoritative columns as the writer.
use super::LocalStore;
use anyhow::Result;
use respire_protocol::{MemoryMeta, PayloadV2};
use serde_json::value::RawValue;
use std::collections::BTreeMap;

impl LocalStore {
    pub(super) fn capture_payload(&self, id: &str, body: &PayloadV2) -> Result<Vec<u8>> {
        // These fields are omitted by the codec, so there is no nested shape to overlay.
        if body.metadata == MemoryMeta::default()
            && body.see_also.is_empty()
            && body.unknown_fields.is_empty()
        {
            return Ok(serde_json::to_vec(body)?);
        }
        // The caller owns the write transaction. This bounded primary-key lookup
        // sees the JSON columns just committed by the shared structured writer.
        let [links, refs, artifact, verification, extensions] =
            super::super::nested_json(&self.connection, id)?;
        // Edits/restores already reconcile typed changes in the shared writer.
        // Bind/delete decode the same head. Capture only selects byte representations.
        let meta = &body.metadata;
        let canonical = [
            (
                "see_also",
                links.as_deref(),
                serde_json::to_string(&body.see_also)?,
            ),
            (
                "source_refs",
                refs.as_deref(),
                serde_json::to_string(&meta.source_refs)?,
            ),
            (
                "artifact",
                artifact.as_deref(),
                serde_json::to_string(&meta.artifact)?,
            ),
            (
                "verification",
                verification.as_deref(),
                serde_json::to_string(&meta.verification)?,
            ),
        ];
        let mut replacements: BTreeMap<&str, &RawValue> = BTreeMap::new();
        for (name, original, encoded) in &canonical {
            if let Some(original) = original {
                if original.trim() != encoded.as_str() {
                    replacements.insert(*name, serde_json::from_str(original)?);
                }
            }
        }
        if let Some(text) = &extensions {
            if text.trim() != serde_json::to_string(&body.unknown_fields)? {
                let raw: BTreeMap<&str, &RawValue> = serde_json::from_str(text)?;
                for (name, value) in &body.unknown_fields {
                    if let Some(original) = raw.get(name.as_str()) {
                        if original.get() != serde_json::to_string(value)? {
                            replacements.insert(name.as_str(), *original);
                        }
                    }
                }
            }
        }
        let encoded = serde_json::to_string(body)?;
        if replacements.is_empty() {
            return Ok(encoded.into_bytes());
        }
        // Canonical rich rows never parse the full body. When an overlay is
        // needed, the actual codec output determines field presence/omission.
        let mut fields: BTreeMap<&str, &RawValue> = serde_json::from_str(&encoded)?;
        let mut replaced = false;
        for (name, value) in replacements {
            if let Some(field) = fields.get_mut(name) {
                *field = value;
                replaced = true;
            }
        }
        if replaced {
            Ok(serde_json::to_vec(&fields)?)
        } else {
            Ok(encoded.into_bytes())
        }
    }
}

#[cfg(test)]
#[path = "structured_payload_tests.rs"]
mod tests;
