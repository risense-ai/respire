//! Upgrade legacy V1 receipts in the caller's conversion transaction.
use crate::{service::v1_memory::item_with_revision, MemoryEngine, SessionKeys, StoredMemory};
use anyhow::{ensure, Context, Result};
use rusqlite::{OptionalExtension, Transaction};
use serde::{de, Deserialize, Deserializer};
use sha2::{Digest, Sha256};

#[cfg(test)]
mod tests;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyReceipt {
    operation_id: String,
    #[serde(deserialize_with = "Option::deserialize")]
    idempotency_key: Option<String>,
    fingerprint: String,
    outcome: String,
    memory_id: String,
    #[serde(deserialize_with = "Option::deserialize")]
    record_revision: Option<String>,
    committed_at: String,
    parent_id: String,
    #[serde(deserialize_with = "snapshot_object")]
    snapshot: StoredMemory,
}

// Derived struct deserializers also accept positional arrays. Require the V1
// object form and let StoredMemory reject duplicate fields before normalization.
fn snapshot_object<'de, D: Deserializer<'de>>(input: D) -> Result<StoredMemory, D::Error> {
    struct Snapshot;
    impl<'de> de::Visitor<'de> for Snapshot {
        type Value = StoredMemory;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("a V1 snapshot object")
        }

        fn visit_map<M: de::MapAccess<'de>>(self, map: M) -> Result<StoredMemory, M::Error> {
            StoredMemory::deserialize(de::value::MapAccessDeserializer::new(map))
        }
    }
    input.deserialize_map(Snapshot)
}

fn convert(key: &str, raw: &str, keys: &SessionKeys, cleared: bool) -> Result<String> {
    ensure!(
        raw.trim_start().starts_with('{'),
        "expected V1 memory receipt object"
    );
    let mut receipt: LegacyReceipt = serde_json::from_str(raw)
        .map_err(|_| anyhow::anyhow!("invalid legacy V1 memory receipt"))?;
    let digest = Sha256::digest(receipt.operation_id.as_bytes());
    ensure!(
        !receipt.operation_id.trim().is_empty()
            && key == format!("v1_memory_receipt_{digest:x}")
            && !receipt.memory_id.trim().is_empty()
            && receipt.snapshot.id == receipt.memory_id
            && !receipt.snapshot.deleted,
        "invalid V1 memory receipt identity"
    );
    ensure!(
        receipt.outcome == "committed"
            && receipt.fingerprint.len() == 64
            && receipt
                .fingerprint
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit())
            && receipt
                .idempotency_key
                .as_ref()
                .is_none_or(|s| !s.trim().is_empty())
            && receipt
                .record_revision
                .as_deref()
                .is_none_or(|s| crate::memory::model::metadata::validate_revision(s).is_ok())
            && chrono::DateTime::parse_from_rfc3339(&receipt.committed_at).is_ok(),
        "invalid V1 memory receipt metadata"
    );
    receipt.snapshot.local_parent_id = receipt.parent_id;
    let entry = MemoryEngine::open(keys, &receipt.snapshot)?;
    ensure!(
        entry.metadata.memory_contract == 0 || receipt.record_revision.is_some(),
        "missing V1 memory receipt evidence"
    );
    let suffix = if cleared {
        r#","purged":true"#.to_owned()
    } else {
        let item = item_with_revision(&entry, receipt.record_revision.as_deref());
        format!(r#","item":{item}"#)
    };
    // Keep the original encrypted snapshot and every serialized field byte intact.
    let end = raw.rfind('}').context("missing V1 memory receipt object")?;
    let mut converted = raw.to_owned();
    converted.insert_str(end, &suffix);
    Ok(converted)
}

/// Call once for a legacy generation. Propagate errors to roll back the whole upgrade.
pub fn convert_v1_memory_receipts(tx: &Transaction<'_>, keys: &SessionKeys) -> Result<()> {
    let mut read = tx.prepare(
        "SELECT key, value, EXISTS(
             SELECT 1 FROM memories WHERE id=json_extract(meta.value,'$.memory_id')
             AND deleted=1 AND ciphertext='' AND nonce=''
         ) FROM meta WHERE key GLOB 'v1_memory_receipt_*' AND key > ?1
         ORDER BY key LIMIT 1",
    )?;
    let mut write = tx.prepare("UPDATE meta SET value = ?1 WHERE key = ?2")?;
    let mut cursor = String::new();
    while let Some((key, raw, cleared)) = read
        .query_row([&cursor], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, bool>(2)?,
            ))
        })
        .optional()?
    {
        let converted = convert(&key, &raw, keys, cleared)?;
        ensure!(
            write.execute((&converted, &key))? == 1,
            "V1 memory receipt missing"
        );
        cursor = key;
    }
    Ok(())
}
