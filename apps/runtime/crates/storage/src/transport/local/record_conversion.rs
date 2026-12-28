//! Preview #391. The caller owns admission, backup, legacy steps and commit.
use super::{schema, structured_record};
use crate::SessionKeys;
use anyhow::{ensure, Result};
use respire_protocol::{LocalRecord, MemoryMeta, PayloadV2};
use rusqlite::{config::DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER as TRIGGERS, Row, Transaction};
use serde_json::Value;

#[cfg(test)]
#[path = "record_conversion_tests.rs"]
mod tests;

/// Propagate errors out of the shared migration transaction for full rollback.
pub(super) fn convert(tx: &Transaction<'_>, keys: &SessionKeys) -> Result<usize> {
    let version: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    ensure!(
        matches!(version, 0 | 1) && !tx.is_autocommit() && tx.db_config(TRIGGERS)?,
        "invalid migration state"
    );
    // SQLite's connection switch excludes TEMP triggers. Reject shadows too.
    ensure!(
        !tx.prepare("SELECT 1 FROM sqlite_temp_schema WHERE tbl_name='memories' COLLATE NOCASE")?
            .exists([])?,
        "temporary memory objects"
    );
    let historical_link = tx
        .prepare("SELECT 1 FROM pragma_table_info('memories') WHERE name='superseded_by'")?
        .exists([])?;
    schema::add_structured_columns(tx)?;
    let expected: usize = tx.query_row("SELECT count(*) FROM memories", [], |r| r.get(0))?;
    ensure!(
        !tx.set_db_config(TRIGGERS, false)?,
        "cannot suspend triggers"
    );
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        convert_rows(tx, keys, historical_link)
    }));
    ensure!(tx.set_db_config(TRIGGERS, true)?, "cannot restore triggers");
    let visited = match result {
        Ok(count) => count?,
        Err(panic) => std::panic::resume_unwind(panic),
    };
    ensure!(visited == expected, "incomplete memory conversion");
    Ok(visited)
}

fn convert_rows(tx: &Transaction<'_>, keys: &SessionKeys, historical_link: bool) -> Result<usize> {
    // Finish each primary-key seek before updating the same table. One live body.
    let mut query = tx.prepare(
        "SELECT id,user,updated_at,deleted,ciphertext,nonce,kind,tags,title,project,computer,
        created_at,parent_id,importance,device,modified_by,superseded_by,memory_contract,summary,
        source_refs,valid_until,review_at,artifact,verification,dirty,
        content IS NULL AND payload_user IS NULL AND payload_updated_at IS NULL AND emotion=-1
        AND supersedes='' AND see_also='[]' AND extensions='{}' AS pristine
        FROM memories WHERE id>?1 ORDER BY id LIMIT 1",
    )?;
    let mut cursor = String::new();
    let mut visited = 0;
    loop {
        let mut rows = query.query([&cursor])?;
        let Some(row) = rows.next()? else { break };
        let id: String = row.get("id")?;
        let user = row.get("user")?;
        let updated_at = row.get("updated_at")?;
        let deleted: u8 = row.get("deleted")?;
        ensure!(
            deleted <= 1 && row.get::<_, u8>("dirty")? <= 1 && row.get::<_, bool>("pristine")?,
            "invalid legacy row"
        );
        let cipher = text(row, "ciphertext")?;
        let nonce = text(row, "nonce")?;
        visited += 1;
        if cipher.is_empty() {
            ensure!(deleted == 1 && nonce.is_empty(), "invalid empty tombstone");
            cursor = id;
            continue;
        }
        let plaintext = keys
            .decrypt_content(cipher, nonce)
            .map_err(|_| anyhow::anyhow!("legacy authentication failed"))?;
        let (payload, nested) =
            decode(tx, &plaintext).map_err(|_| anyhow::anyhow!("invalid legacy payload"))?;
        drop(plaintext);
        reconcile(tx, row, &payload, historical_link)?;
        drop(rows);
        let record = LocalRecord {
            id,
            user,
            updated_at,
            deleted: deleted == 1,
            payload,
        };
        structured_record::write(tx, &record, None)?;
        // Typed serialization inserts absent optional keys as null. Restore
        // authenticated shapes in the same columns, never a shadow payload.
        if let Some((refs, artifact, verification)) = nested {
            let changed = tx
                .prepare_cached(
                    "UPDATE memories SET source_refs=?2,artifact=?3,verification=?4 WHERE id=?1",
                )?
                .execute(rusqlite::params![record.id, refs, artifact, verification])?;
            ensure!(changed == 1, "missing nested metadata destination");
        }
        cursor = record.id;
    }
    Ok(visited)
}

fn text<'a>(row: &'a Row<'_>, name: &str) -> Result<&'a str> {
    Ok(row.get_ref(name)?.as_str()?)
}

type Nested = (String, Option<String>, Option<String>);

fn strict_json<T: serde::de::DeserializeOwned>(tx: &Transaction<'_>, input: &str) -> Result<T> {
    // Flattened extension maps would silently keep the last duplicate key.
    let mut duplicates = tx.prepare_cached(
        "SELECT 1 FROM json_tree(?1) WHERE typeof(key)='text'
         GROUP BY parent,key HAVING count(*)>1 LIMIT 1",
    )?;
    ensure!(!duplicates.exists([input])?, "duplicate JSON key");
    Ok(serde_json::from_str(input)?)
}

fn decode(tx: &Transaction<'_>, plaintext: &str) -> Result<(PayloadV2, Option<Nested>)> {
    let raw: Value = strict_json(tx, plaintext)?;
    let nested = if raw["artifact"].is_null() && raw["verification"].is_null() {
        None
    } else {
        let optional = |key: &str| (!raw[key].is_null()).then(|| raw[key].to_string());
        Some((
            optional("source_refs").unwrap_or_else(|| "[]".into()),
            optional("artifact"),
            optional("verification"),
        ))
    };
    Ok((serde_json::from_value(raw)?, nested))
}

fn reconcile(
    tx: &Transaction<'_>,
    row: &Row<'_>,
    payload: &PayloadV2,
    historical_link: bool,
) -> Result<()> {
    for (column, authenticated) in [
        ("kind", &payload.kind),
        ("tags", &payload.tags),
        ("title", &payload.title),
        ("project", &payload.project),
        ("computer", &payload.computer),
        ("parent_id", &payload.parent_id),
        ("importance", &payload.importance),
        ("device", &payload.device),
        ("modified_by", &payload.modified_by),
    ] {
        let projected = text(row, column)?;
        ensure!(
            projected == authenticated,
            "legacy projection mismatch: {column}"
        );
    }
    ensure!(
        text(row, "created_at")? == payload.created_at,
        "creation time mismatch"
    );
    if historical_link {
        ensure!(
            row.get_ref("superseded_by")?
                .as_str_or_null()?
                .unwrap_or_default()
                == payload.superseded_by,
            "legacy relationship mismatch"
        );
    }
    let metadata = MemoryMeta {
        memory_contract: row.get("memory_contract")?,
        summary: row.get("summary")?,
        source_refs: strict_json(tx, text(row, "source_refs")?)?,
        valid_until: row.get("valid_until")?,
        review_at: row.get("review_at")?,
        artifact: row
            .get_ref("artifact")?
            .as_str_or_null()?
            .map(|input| strict_json(tx, input))
            .transpose()?,
        verification: row
            .get_ref("verification")?
            .as_str_or_null()?
            .map(|input| strict_json(tx, input))
            .transpose()?,
    };
    // #364 extension: #359 stored a default review projection beside an
    // authenticated contract-one artifact. Reject conflicting projections.
    ensure!(
        metadata == payload.metadata
            || (metadata == MemoryMeta::default()
                && payload.metadata.memory_contract == 1
                && payload.metadata.artifact.is_some()
                && payload.metadata
                    == MemoryMeta {
                        memory_contract: 1,
                        artifact: payload.metadata.artifact.clone(),
                        ..Default::default()
                    }),
        "legacy metadata mismatch"
    );
    Ok(())
}
