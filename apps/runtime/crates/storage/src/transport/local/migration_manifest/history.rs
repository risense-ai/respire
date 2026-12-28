use super::{scan, Manifest};
use crate::{SessionKeys, StoredMemory};
use anyhow::{ensure, Result};
use respire_protocol::PayloadV2;
use rusqlite::Connection;
use serde::Deserialize;

#[derive(Debug, PartialEq)]
pub(in super::super) enum Version {
    Memory(String),
    Outgoing(String),
    Inbox(String, i64),
    RemoteHead(String, i64),
    Receipt(String),
}

#[derive(Deserialize)]
struct Receipt {
    memory_id: String,
    snapshot: StoredMemory,
}

/// Stream the authenticated source to the conversion owner without staging a
/// second history. A missing payload denotes an explicitly cleared tombstone.
#[cfg(test)]
pub(in super::super) fn read_source(
    db: &Connection,
    keys: &SessionKeys,
    mut visit: impl FnMut(Version, Option<PayloadV2>) -> Result<()>,
) -> Result<Manifest> {
    walk(db, keys, |version, body, _| visit(version, body))
}

pub(super) fn walk(
    db: &Connection,
    keys: &SessionKeys,
    mut visit: impl FnMut(Version, Option<PayloadV2>, Option<&str>) -> Result<()>,
) -> Result<Manifest> {
    scan(db, &[], |table, row| {
        let (version, stored) = match table {
            "memories" | "sync_outbox" => {
                let version = if table == "memories" {
                    Version::Memory(row.get("id")?)
                } else {
                    Version::Outgoing(row.get("op_id")?)
                };
                let deleted: i64 = row.get("deleted")?;
                ensure!(matches!(deleted, 0 | 1), "invalid local deletion flag");
                return decode(
                    keys,
                    version,
                    row.get_ref("ciphertext")?.as_str()?,
                    row.get_ref("nonce")?.as_str()?,
                    deleted == 1,
                    &mut visit,
                );
            }
            "sync_inbox" | "sync_remote_heads" => {
                // Recorded remote failures remain opaque. The manifest includes
                // every original wire byte and reason, even for invalid JSON.
                if !row.get_ref("decode_error")?.as_str()?.is_empty() {
                    return Ok(());
                }
                let id: String = row.get("id")?;
                let rev = row.get("rev")?;
                let wire = row.get_ref("wire")?.as_str()?;
                if table == "sync_remote_heads" && wire.is_empty() {
                    ensure!(has_inbox(db, &id, rev)?, "missing remote head evidence");
                    return Ok(());
                }
                let stored: StoredMemory = serde_json::from_str(wire)
                    .map_err(|_| anyhow::anyhow!("malformed remote history"))?;
                ensure!(id == stored.id, "remote history identity mismatch");
                let version = if table == "sync_inbox" {
                    Version::Inbox(row.get("epoch")?, rev)
                } else {
                    Version::RemoteHead(id, rev)
                };
                (version, stored)
            }
            "meta" => {
                let key = row.get_ref("key")?.as_str()?;
                if !key.starts_with("v1_memory_receipt_") {
                    return Ok(());
                }
                let receipt: Receipt = serde_json::from_str(row.get_ref("value")?.as_str()?)
                    .map_err(|_| anyhow::anyhow!("malformed local receipt"))?;
                ensure!(
                    receipt.memory_id == receipt.snapshot.id,
                    "receipt identity mismatch"
                );
                (Version::Receipt(key.to_owned()), receipt.snapshot)
            }
            _ => return Ok(()),
        };
        decode(
            keys,
            version,
            &stored.ciphertext,
            &stored.nonce,
            stored.deleted,
            &mut visit,
        )
    })
}

fn has_inbox(db: &Connection, id: &str, rev: i64) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM main.sync_inbox WHERE id=?1 AND rev=?2
        AND epoch=(SELECT value FROM main.meta WHERE key='sync_v2_epoch'))",
        (id, rev),
        |r| r.get(0),
    )?)
}

fn decode(
    keys: &SessionKeys,
    version: Version,
    ciphertext: &str,
    nonce: &str,
    deleted: bool,
    visit: &mut impl FnMut(Version, Option<PayloadV2>, Option<&str>) -> Result<()>,
) -> Result<()> {
    if deleted && ciphertext.is_empty() && nonce.is_empty() {
        return visit(version, None, None);
    }
    let plaintext = keys
        .decrypt_content(ciphertext, nonce)
        .map_err(|_| anyhow::anyhow!("unreadable migration history"))?;
    let payload = serde_json::from_str(&plaintext)
        .map_err(|_| anyhow::anyhow!("invalid migration payload"))?;
    visit(version, Some(payload), Some(&plaintext))
}
