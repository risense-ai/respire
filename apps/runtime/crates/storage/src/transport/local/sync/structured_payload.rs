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
        let meta = &body.metadata;
        let replacements = [
            (
                "see_also",
                super::super::unchanged_json(links, &body.see_also)?,
            ),
            (
                "source_refs",
                super::super::unchanged_json(refs, &meta.source_refs)?,
            ),
            (
                "artifact",
                super::super::unchanged_json(artifact, &meta.artifact)?,
            ),
            (
                "verification",
                super::super::unchanged_json(verification, &meta.verification)?,
            ),
        ];
        // Borrow raw slices instead of copying the full content into a Value or
        // boxed RawValue. Only bound capture pays this second serialization pass.
        let encoded = serde_json::to_string(body)?;
        let mut fields: BTreeMap<&str, &RawValue> = serde_json::from_str(&encoded)?;
        let mut replaced = false;
        for (name, text) in &replacements {
            if fields
                .get(name)
                .is_some_and(|value| value.get() != text.trim())
            {
                fields.insert(name, serde_json::from_str(text)?);
                replaced = true;
            }
        }
        if let Some(text) = &extensions {
            let raw: BTreeMap<&str, &RawValue> = serde_json::from_str(text)?;
            for (name, value) in &body.unknown_fields {
                if let Some(original) = raw.get(name.as_str()) {
                    if fields
                        .get(name.as_str())
                        .is_some_and(|value| value.get() != original.get())
                        && serde_json::from_str::<serde_json::Value>(original.get())? == *value
                    {
                        fields.insert(name, original);
                        replaced = true;
                    }
                }
            }
        }
        if replaced {
            Ok(serde_json::to_vec(&fields)?)
        } else {
            // Preserve the existing codec's byte order and reuse its allocation
            // for the overwhelmingly common canonical-column case.
            Ok(encoded.into_bytes())
        }
    }
}
