//! Compare authenticated versions in primary-key order, independently of the
//! conversion cursor. Legacy evidence stays in the typed SQL manifest.
use super::{
    fingerprint,
    history::{self, Version},
    read, Fingerprint, Manifest,
};
use crate::{
    transport::local::{
        structured_record,
        sync::pending_conversion::{Inventory, Recovery},
    },
    SessionKeys,
};
use anyhow::{ensure, Context, Result};
use respire_protocol::PayloadV2;
use rusqlite::{Connection, Transaction};
use sha2::{Digest, Sha256};

pub(in crate::transport::local) struct Before {
    source: Manifest,
    heads: [u8; 32],
    evidence: Fingerprint,
    receipts: [u8; 32],
    device: bool,
}

fn head(hash: &mut Sha256, id: &str, payload: Option<&PayloadV2>) -> Result<()> {
    // JSON tuple framing distinguishes absent bodies, empty strings and every
    // variable-width key. Payload extensions are ordered maps.
    serde_json::to_writer(hash, &(id, payload))?;
    Ok(())
}

fn evidence(db: &Connection) -> Result<Fingerprint> {
    // #391 reconciles the legacy projections. Only the computed prefix and
    // authenticated review JSON may change representation.
    fingerprint(
        db,
        "SELECT id,user,updated_at,deleted,dirty,ciphertext,nonce,embedding_enc,
        embedding,recall_count,kind,tags,title,project,computer,created_at,parent_id,
        importance,device,modified_by,summary,valid_until,review_at,
        CASE WHEN ciphertext='' THEN content_head END,
        CASE WHEN ciphertext='' THEN memory_contract END,
        CASE WHEN ciphertext='' THEN source_refs END,
        CASE WHEN ciphertext='' THEN artifact END,
        CASE WHEN ciphertext='' THEN verification END FROM memories ORDER BY id",
        &["id".into()],
        &[],
        |_| Ok(()),
    )
}

// Predict the exact retained bytes from the authenticated historical snapshot,
// never from the new head or from data supplied by the conversion callback.
fn metadata(db: &Connection, legacy: Option<&SessionKeys>) -> Result<[u8; 32]> {
    #[derive(serde::Deserialize)]
    struct Receipt {
        snapshot: crate::StoredMemory,
        #[serde(default)]
        parent_id: String,
        record_revision: Option<String>,
    }
    let mut digest = Sha256::new();
    let mut query = db.prepare("SELECT key,value FROM meta ORDER BY key")?;
    let mut cleared = db.prepare(
        "SELECT EXISTS(SELECT 1 FROM memories WHERE id=?1 AND deleted=1 AND ciphertext='' AND nonce='')"
    )?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        let key = row.get_ref(0)?.as_str()?;
        let raw = row.get_ref(1)?.as_str()?;
        if let Some(keys) = legacy.filter(|_| key.starts_with("v1_memory_receipt_")) {
            let mut receipt: Receipt = serde_json::from_str(raw)?;
            receipt.snapshot.local_parent_id = receipt.parent_id;
            let entry = crate::MemoryEngine::open(keys, &receipt.snapshot)?;
            let purged = cleared.query_row([&entry.id], |row| row.get::<_, bool>(0))?;
            let field = if purged {
                r#","purged":true"#.to_owned()
            } else {
                let item = respire_protocol::v1_memory::item_with_revision(
                    &entry,
                    receipt.record_revision.as_deref(),
                );
                format!(r#","item":{item}"#)
            };
            let end = raw.rfind('}').context("missing receipt object")?;
            let expected = format!("{}{}{}", &raw[..end], field, &raw[end..]);
            serde_json::to_writer(&mut digest, &(key, expected))?;
        } else {
            serde_json::to_writer(&mut digest, &(key, raw))?;
        }
    }
    Ok(digest.finalize().into())
}

pub(in crate::transport::local) fn capture(
    tx: &Transaction<'_>,
    keys: &SessionKeys,
    device: bool,
) -> Result<Before> {
    let mut digest = Sha256::new();
    let source = history::walk(tx, keys, |version, payload, raw| {
        if let Version::Memory(id) = version {
            head(&mut digest, &id, payload.as_ref())?;
            if let Some(raw) = raw {
                let value: serde_json::Value = serde_json::from_str(raw)?;
                let refs = value
                    .get("source_refs")
                    .map_or_else(|| "[]".to_string(), ToString::to_string);
                let nested = |name: &str| {
                    value
                        .get(name)
                        .filter(|v| !v.is_null())
                        .map(ToString::to_string)
                };
                serde_json::to_writer(
                    &mut digest,
                    &(refs, nested("artifact"), nested("verification")),
                )?;
            }
        }
        Ok(())
    })?;
    Ok(Before {
        source,
        heads: digest.finalize().into(),
        evidence: evidence(tx)?,
        receipts: metadata(tx, Some(keys))?,
        device,
    })
}

impl Before {
    pub(in crate::transport::local) fn verify(
        mut self,
        tx: &Transaction<'_>,
        queue: Inventory,
    ) -> Result<()> {
        let mut digest = Sha256::new();
        let mut query = tx.prepare(&format!(
            "SELECT {},content_head FROM memories ORDER BY id",
            structured_record::FIELDS
        ))?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            let record = structured_record::decode(row)?;
            let payload = record.as_ref().map(|r| &r.payload);
            if let Some(body) = payload {
                ensure!(
                    body.content
                        .chars()
                        .take(500)
                        .eq(row.get_ref("content_head")?.as_str()?.chars()),
                    "incorrect content prefix"
                );
            } else {
                ensure!(
                    row.get_ref("see_also")?.as_str()? == "[]"
                        && row.get_ref("extensions")?.as_str()? == "{}"
                        && row.get_ref("supersedes")?.as_str()?.is_empty()
                        && row.get_ref("superseded_by")?.as_str()?.is_empty()
                        && row.get::<_, f64>("emotion")? == -1.,
                    "unexpected tombstone content"
                );
            }
            head(&mut digest, row.get_ref("id")?.as_str()?, payload)?;
            if let Some(body) = payload {
                ensure!(
                    row.get_ref("extensions")?.as_str()?
                        == serde_json::to_string(&body.unknown_fields)?
                        && row.get_ref("see_also")?.as_str()?
                            == serde_json::to_string(&body.see_also)?,
                    "noncanonical structured JSON"
                );
                serde_json::to_writer(
                    &mut digest,
                    &(
                        row.get_ref("source_refs")?.as_str()?,
                        row.get_ref("artifact")?.as_str_or_null()?,
                        row.get_ref("verification")?.as_str_or_null()?,
                    ),
                )?;
            }
        }
        ensure!(
            self.heads == <[u8; 32]>::from(digest.finalize()),
            "logical head mismatch"
        );
        ensure!(
            self.evidence == evidence(tx)?,
            "legacy memory evidence mismatch"
        );
        ensure!(self.receipts == metadata(tx, None)?, "metadata mismatch");
        let mut target = read(tx)?;
        for table in ["memories", "meta"] {
            self.source.retained.remove(table);
            target.retained.remove(table);
        }
        // Only the declared device transition can remove pending sendability.
        ensure!(
            self.device == (queue.recovery == Recovery::LocalHistory),
            "queue binding mismatch"
        );
        let state = if self.device {
            "device_pending"
        } else {
            "pending"
        };
        let versions: usize = tx.query_row(
            "SELECT count(*) FROM sync_outbox WHERE state=?1",
            [state],
            |r| r.get(0),
        )?;
        ensure!(
            queue.versions == versions && queue.backfilled == 0,
            "pending inventory mismatch"
        );
        ensure!(
            !tx.prepare("SELECT 1 FROM sync_outbox WHERE local_payload IS NOT NULL OR state=?1")?
                .exists([if self.device {
                    "pending"
                } else {
                    "device_pending"
                }])?,
            "unexpected migrated queue state"
        );
        let original = &self.source.retained["sync_outbox"];
        let pending = fingerprint(
            tx,
            "SELECT seq,op_id,id,base_rev,parent_op_id,user,ciphertext,nonce,
                    embedding_enc,updated_at,deleted,
                    CASE state WHEN 'device_pending' THEN 'pending' ELSE state END AS state
             FROM sync_outbox ORDER BY seq",
            &original.keys,
            &[],
            |_| Ok(()),
        )?;
        ensure!(pending == *original, "pending evidence mismatch");
        self.source.retained.remove("sync_outbox");
        target.retained.remove("sync_outbox");
        ensure!(
            self.source.retained == target.retained,
            "retained authority mismatch"
        );
        Ok(())
    }
}
