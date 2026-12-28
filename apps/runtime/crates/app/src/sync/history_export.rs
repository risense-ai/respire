//! Explicit local JSON export. Opaque fields are data, not admitted write input.
use crate::{SessionKeys, StoredMemory};
use anyhow::{Context, Result};
use respire_protocol::{Kind, PayloadV2};
use serde_json::{json, Value};

#[cfg(test)]
#[path = "history_export_tests.rs"]
mod tests;

/// Export the exact authenticated JSON independently of optional validated entry
/// display. This does not grant permission to edit or send unsupported metadata.
pub fn describe(keys: &SessionKeys, blob: &StoredMemory) -> Result<Value> {
    if blob.deleted && blob.ciphertext.is_empty() && blob.nonce.is_empty() {
        return Ok(json!({"id":blob.id,"deleted":true,"purged":true,"record":null}));
    }
    let plaintext = keys
        .decrypt_content(&blob.ciphertext, &blob.nonce)
        .context("history authentication failed")?;
    serde_json::from_str::<serde::de::IgnoredAny>(&plaintext)
        .map_err(|_| anyhow::anyhow!("history payload parse failed"))?;
    let mut out = json!({"id":blob.id,"deleted":blob.deleted,"record":{
        "id":blob.id,"user":blob.user,"updated_at":blob.updated_at,"deleted":blob.deleted,
        "payload_json":plaintext
    }});
    let Ok(payload) = serde_json::from_str::<PayloadV2>(&plaintext) else {
        out["entry_unavailable"] = json!(true);
        return Ok(out);
    };
    let displayable = payload.metadata.validate().is_ok()
        && respire_protocol::metadata::validate_extra_fields(&payload.unknown_fields).is_ok();
    let contract = payload.metadata.memory_contract;
    match payload.into_entry(blob.id.clone()) {
        Ok(entry)
            if displayable
                && (contract != 0
                    || !matches!(
                        entry.kind,
                        Kind::Hypothesis | Kind::Reflection | Kind::SelfNote
                    )) =>
        {
            out["entry"] = serde_json::to_value(entry)?;
        }
        _ => out["entry_unavailable"] = json!(true),
    }
    Ok(out)
}
