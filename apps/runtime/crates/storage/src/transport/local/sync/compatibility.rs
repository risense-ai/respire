//! Preserve loss signatures, not alleged writer versions. Never infer edit intent.
use super::*;
use respire_protocol::PayloadV2;
use serde_json::Value;

// Additions retain old facts. Reordering arrays, removing duplicates, changing
// opaque values and removing even null-valued keys do not.
fn retains(old: &Value, incoming: &Value) -> bool {
    match (old, incoming) {
        (Value::Object(old), Value::Object(incoming)) => old
            .iter()
            .all(|(key, value)| incoming.get(key).is_some_and(|next| retains(value, next))),
        (Value::Array(old), Value::Array(incoming)) => {
            incoming.len() >= old.len()
                && old
                    .iter()
                    .zip(incoming)
                    .all(|(old, next)| retains(old, next))
        }
        _ => old == incoming,
    }
}

fn needs_preservation(old: &PayloadV2, next: &PayloadV2) -> Result<bool> {
    Ok(
        (old.kind != next.kind && old.kind.trim().to_lowercase() == next.kind)
            || (old.tags != next.tags
                && old
                    .tags
                    .split(',')
                    .map(str::trim)
                    .filter(|tag| !tag.is_empty())
                    .collect::<Vec<_>>()
                    .join(",")
                    == next.tags)
            || (!old.supersedes.is_empty() && old.supersedes != next.supersedes)
            || (!old.superseded_by.is_empty() && old.superseded_by != next.superseded_by)
            || (old.see_also != next.see_also
                && !retains(
                    &serde_json::to_value(&old.see_also)?,
                    &serde_json::to_value(&next.see_also)?,
                ))
            || (old.metadata != next.metadata
                && old.metadata != Default::default()
                && !retains(
                    &serde_json::to_value(&old.metadata)?,
                    &serde_json::to_value(&next.metadata)?,
                ))
            || (old.unknown_fields != next.unknown_fields
                && !retains(
                    &serde_json::to_value(&old.unknown_fields)?,
                    &serde_json::to_value(&next.unknown_fields)?,
                )),
    )
}

impl LocalStore {
    pub(super) fn preserve_compatibility_original(
        &self,
        keys: &SessionKeys,
        incoming: &LocalRecord,
    ) -> Result<()> {
        anyhow::ensure!(
            !self.connection.is_autocommit(),
            "received write requires a transaction"
        );
        let Some(original) = self.read_record(&incoming.id)? else {
            return Ok(());
        };
        if !needs_preservation(&original.payload, &incoming.payload)? {
            return Ok(());
        }

        // The structured original may contain opaque extensions which ordinary
        // outbound edits deliberately refuse. Seal the complete typed authority
        // directly for local recovery; never put this snapshot in the send queue.
        let mut saved = StoredMemory::new_pending(original.id, original.user);
        saved.updated_at = original.updated_at;
        saved.deleted = original.deleted;
        (saved.nonce, saved.ciphertext) =
            keys.encrypt_content(&serde_json::to_string(&original.payload)?)?;
        let epoch = format!("local:compatibility:{}", uuid::Uuid::new_v4());
        self.connection.execute(
            "INSERT INTO sync_inbox(epoch,rev,id,status,wire)
             VALUES(?1,1,?2,'conflict_saved',?3)",
            params![epoch, saved.id, serde_json::to_string(&saved)?],
        )?;
        self.connection.execute(
            "INSERT INTO sync_conflict_analysis(epoch,rev,kind,head_rev,reason)
             VALUES(?1,1,'needs_review',0,'incoming_compatibility_field_loss')",
            [epoch],
        )?;
        Ok(())
    }
}
