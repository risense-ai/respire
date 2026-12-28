//! Preview #392. Run before legacy startup backfill in the admitted migration
//! transaction. Propagate errors to the caller for rollback with the head DDL.
use super::SessionKeys;
use anyhow::{ensure, Result};
use respire_protocol::PayloadV2;
use rusqlite::{OptionalExtension, Transaction};

#[cfg(test)]
#[path = "pending_conversion_tests.rs"]
mod tests;

// Admission verifies installation, database, binding and generation. Never
// infer eligibility from payload.user or the presence of a cursor.
#[derive(Clone, Copy)]
pub enum Binding<'a> {
    Device,
    Bound { epoch: Option<&'a str> },
}

#[derive(Debug, PartialEq)]
pub(in crate::transport::local) enum Recovery {
    LocalHistory,
    RefetchV1,
    RetryV2,
}

#[derive(Debug)]
pub(in crate::transport::local) struct Inventory {
    pub(in crate::transport::local) recovery: Recovery,
    pub(in crate::transport::local) versions: usize,
    pub(in crate::transport::local) backfilled: usize,
}

/// Supply only IDs independently established as predating capture. Missing
/// rows alone cannot distinguish lost identities from uncaptured edits.
pub(in crate::transport::local) fn convert(
    tx: &Transaction<'_>,
    keys: &SessionKeys,
    verified: Option<Binding<'_>>,
    uncaptured: &[&str],
    mut history: impl FnMut(&str, Option<&str>) -> Result<()>,
) -> Result<Inventory> {
    let version: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    ensure!(
        matches!(version, 0 | 1) && !tx.is_autocommit(),
        "invalid migration state"
    );
    let epoch: Option<String> = tx
        .query_row(
            "SELECT value FROM meta WHERE key='sync_v2_epoch'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    let recovery = match verified {
        Some(Binding::Device) if epoch.is_none() => Recovery::LocalHistory,
        Some(Binding::Bound {
            epoch: Some(expected),
        }) if !expected.is_empty() && epoch.as_deref() == Some(expected) => Recovery::RetryV2,
        Some(Binding::Bound { epoch: None }) if epoch.is_none() => Recovery::RefetchV1,
        _ => anyhow::bail!("unverified queue binding"),
    };
    ensure!(
        !tx.prepare("SELECT 1 FROM pragma_table_info('sync_outbox') WHERE name='local_payload'")?
            .exists([])?,
        "already converted queue"
    );
    ensure!(
        !tx.prepare(
            "SELECT 1 FROM sync_resolution_outbox r
             LEFT JOIN sync_outbox o ON o.op_id=r.restore_op_id
             WHERE r.epoch='' OR (r.restore_op_id IS NOT NULL AND
                 (o.seq IS NULL OR o.state NOT IN ('pending','applied','conflict_saved')))"
        )?
        .exists([])?,
        "missing restore evidence"
    );
    ensure!(
        !tx.prepare(
            "SELECT 1 FROM sync_outbox WHERE state NOT IN
             ('pending','applied','legacy','legacy_rejected','conflict_saved')
             AND state NOT GLOB 'rebased:*'"
        )?
        .exists([])?,
        "unknown legacy operation state"
    );
    let backfilled = backfill(tx, uncaptured)?;
    // #376 uses the greatest retained sequence across all states. Verify
    // original routing and envelope evidence before relying on that mapping.
    ensure!(
        !tx.prepare(
            "SELECT 1 FROM memories m LEFT JOIN sync_outbox o ON o.seq=(
                 SELECT seq FROM sync_outbox WHERE id=m.id ORDER BY seq DESC LIMIT 1)
             WHERE m.dirty=1 AND (o.state IS NOT 'pending' OR o.user IS NOT m.user
                 OR o.updated_at IS NOT m.updated_at OR o.deleted IS NOT m.deleted
                 OR o.ciphertext IS NOT m.ciphertext OR o.nonce IS NOT m.nonce)"
        )?
        .exists([])?,
        "unverified dirty head"
    );
    let mut query = tx.prepare(
        "SELECT o.*,p.seq AS parent_seq,p.id AS parent_id
        FROM sync_outbox o LEFT JOIN sync_outbox p ON p.op_id=o.parent_op_id
        WHERE o.state='pending' ORDER BY o.seq",
    )?;
    let mut rows = query.query([])?;
    let mut versions = 0;
    while let Some(row) = rows.next()? {
        let seq: i64 = row.get("seq")?;
        let op = row.get_ref("op_id")?.as_str()?;
        let id = row.get_ref("id")?.as_str()?;
        let deleted: u8 = row.get("deleted")?;
        ensure!(
            seq > 0
                && !op.trim().is_empty()
                && !id.trim().is_empty()
                && deleted <= 1
                && row
                    .get::<_, Option<i64>>("base_rev")?
                    .is_none_or(|rev| rev >= 0),
            "invalid operation identity"
        );
        for name in ["user", "updated_at", "embedding_enc"] {
            row.get_ref(name)?.as_str()?;
        }
        if row.get_ref("parent_op_id")?.as_str_or_null()?.is_some() {
            ensure!(
                row.get::<_, i64>("parent_seq")? < seq && row.get_ref("parent_id")?.as_str()? == id,
                "invalid operation parent"
            );
        }
        let cipher = row.get_ref("ciphertext")?.as_str()?;
        let nonce = row.get_ref("nonce")?.as_str()?;
        if cipher.is_empty() {
            ensure!(
                deleted == 1 && nonce.is_empty(),
                "invalid empty pending envelope"
            );
            history(op, None)?;
        } else {
            let raw = keys
                .decrypt_content(cipher, nonce)
                .map_err(|_| anyhow::anyhow!("pending authentication failed"))?;
            // As in #391, flattened extension maps must not hide duplicate keys.
            ensure!(
                !tx.prepare_cached(
                    "SELECT 1 FROM json_tree(?1) WHERE typeof(key)='text'
                GROUP BY parent,key HAVING count(*)>1 LIMIT 1"
                )?
                .exists([&raw])?
                    && serde_json::from_str::<PayloadV2>(&raw).is_ok(),
                "invalid pending payload"
            );
            history(op, Some(&raw))?;
        }
        versions += 1;
    }
    drop(rows);
    // #381 seals only unsealed edits. Keep the original envelope and NULL
    // local_payload. Device history must never enter a later upload.
    tx.execute_batch(include_str!("structured_capture.sql"))?;
    if recovery == Recovery::LocalHistory {
        let retained = tx.execute(
            "UPDATE sync_outbox SET state='device_pending' WHERE state='pending'",
            [],
        )?;
        ensure!(retained == versions, "incomplete device history");
    }
    Ok(Inventory {
        recovery,
        versions,
        backfilled,
    })
}

pub(in crate::transport::local) fn backfill(tx: &Transaction<'_>, uncaptured: &[&str]) -> Result<usize> {
    // Match #359's NULL base and parent, even with older distinct snapshots.
    let mut insert = tx.prepare(
        "INSERT INTO sync_outbox(op_id,id,base_rev,user,ciphertext,nonce,updated_at,deleted)
         SELECT lower(hex(randomblob(16))),id,NULL,user,ciphertext,nonce,updated_at,deleted
         FROM memories m WHERE id=?1 AND dirty=1 AND NOT EXISTS(
             SELECT 1 FROM sync_outbox o WHERE o.id=m.id AND o.ciphertext=m.ciphertext
             AND o.nonce=m.nonce AND o.updated_at=m.updated_at AND o.deleted=m.deleted)",
    )?;
    for id in uncaptured {
        ensure!(insert.execute([id])? == 1, "ambiguous legacy capture");
    }
    Ok(uncaptured.len())
}
