//! Preview #369 test-only preparation. The caller owns transaction, lifecycle and sync policy.
use anyhow::{ensure, Result};
use respire_protocol::{LocalRecord, MemoryMeta, PayloadV2};
use rusqlite::{named_params, Connection, OptionalExtension, Row};
use serde::{de::DeserializeOwned, Serialize};

#[cfg(test)]
#[path = "structured_record_tests.rs"]
mod tests;

/// Supply the new dirty flag for a store, or None to preserve it on an existing row.
/// The conversion caller reconciles legacy projections before supplying the record.
pub(super) fn write(db: &Connection, record: &LocalRecord, dirty: Option<bool>) -> Result<()> {
    // Legacy conversion runs before queue installation. Only clean writes
    // can encounter an existing offline edit that must remain protected.
    if dirty == Some(false) && db.prepare_cached(
        "SELECT 1 FROM memories WHERE id=?1 AND dirty=1"
    )?.exists([&record.id])? {
        let device = db.prepare_cached(
            "SELECT state='device_pending' FROM sync_outbox WHERE id=?1 ORDER BY seq DESC LIMIT 1"
        )?.query_row([&record.id], |row| row.get::<_, bool>(0))?;
        ensure!(device, "pending record cannot be replaced");
    }
    let payload = &record.payload;
    let meta = &payload.metadata;
    ensure!(payload.emotion.is_finite(), "non-finite emotion");
    // Reuse authoritative column text only when its typed value is unchanged.
    // This covers EditOrigin, review, import and tombstone callers alike, without
    // a shadow payload or any change to application write validation. The caller
    // holds the write transaction, so this primary-key read and UPSERT are atomic.
    let [links, refs, artifact, verification, extensions] = nested_json(db, &record.id)?;
    let head_end = payload
        .content
        .char_indices()
        .nth(500)
        .map_or(payload.content.len(), |(offset, _)| offset);
    // Historical NOT NULL evidence columns have no defaults. SQLite checks
    // the insert before ON CONFLICT, whose update preserves the original tuple.
    let changed = db.prepare_cached(
        "INSERT INTO memories (
            id, user, updated_at, deleted, dirty, kind, tags, title, content, payload_user,
            ciphertext, nonce, embedding_enc,
            payload_updated_at, computer, project, created_at, parent_id, importance, device,
            modified_by, emotion, supersedes, superseded_by, see_also, content_head,
            memory_contract, summary, source_refs, valid_until, review_at, artifact,
            verification, extensions)
         SELECT
            :id, :user, :updated_at, :deleted, coalesce(:dirty,0), :kind, :tags, :title, :content,
            :payload_user, '', '', '', :payload_updated_at, :computer, :project, :created_at, :parent_id,
            :importance, :device, :modified_by, :emotion, :supersedes, :superseded_by,
            :see_also, :content_head, :memory_contract, :summary, :source_refs, :valid_until,
            :review_at, :artifact, :verification, :extensions
         WHERE :dirty IS NOT NULL OR EXISTS (SELECT 1 FROM memories WHERE id=:id)
         ON CONFLICT(id) DO UPDATE SET
            user=:user, updated_at=:updated_at, deleted=:deleted, dirty=coalesce(:dirty,memories.dirty),
            kind=:kind, tags=:tags, title=:title, content=:content, payload_user=:payload_user,
            payload_updated_at=:payload_updated_at, computer=:computer, project=:project,
            created_at=:created_at, parent_id=:parent_id, importance=:importance,
            device=:device, modified_by=:modified_by, emotion=:emotion, supersedes=:supersedes,
            superseded_by=:superseded_by, see_also=:see_also, content_head=:content_head,
            memory_contract=:memory_contract, summary=:summary, source_refs=:source_refs,
            valid_until=:valid_until, review_at=:review_at, artifact=:artifact,
            verification=:verification, extensions=:extensions
         WHERE :dirty IS NULL OR memories.content IS NOT NULL",
    )?.execute(named_params! {
        ":id": record.id,
        ":user": record.user,
        ":updated_at": record.updated_at,
        ":deleted": record.deleted,
        ":dirty": dirty,
        ":kind": payload.kind,
        ":tags": payload.tags,
        ":title": payload.title,
        ":content": payload.content,
        ":payload_user": payload.user,
        ":payload_updated_at": payload.updated_at,
        ":computer": payload.computer,
        ":project": payload.project,
        ":created_at": payload.created_at,
        ":parent_id": payload.parent_id,
        ":importance": payload.importance,
        ":device": payload.device,
        ":modified_by": payload.modified_by,
        ":emotion": payload.emotion,
        ":supersedes": payload.supersedes,
        ":superseded_by": payload.superseded_by,
        ":see_also": unchanged_json(links, &payload.see_also)?,
        ":content_head": &payload.content[..head_end],
        ":memory_contract": meta.memory_contract,
        ":summary": meta.summary,
        ":source_refs": unchanged_json(refs, &meta.source_refs)?,
        ":valid_until": meta.valid_until,
        ":review_at": meta.review_at,
        ":artifact": meta.artifact.as_ref().map(|value| unchanged_json(artifact, value)).transpose()?,
        ":verification": meta.verification.as_ref().map(|value| unchanged_json(verification, value)).transpose()?,
        ":extensions": unchanged_json(extensions, &payload.unknown_fields)?,
    })?;
    ensure!(changed == 1, "missing, pending or purged record for update");
    Ok(())
}

fn unchanged_json<T: Serialize + DeserializeOwned + PartialEq>(
    original: Option<String>, value: &T,
) -> Result<String> {
    let encoded = serde_json::to_string(value)?;
    if let Some(original) = original {
        // Canonical rows avoid a second parse. Other rows retain whitespace,
        // nested unknown fields and omitted/null distinctions until edited.
        if original == encoded || serde_json::from_str::<T>(&original)? == *value {
            return Ok(original);
        }
    }
    Ok(encoded)
}

fn nested_json(db: &Connection, id: &str) -> Result<[Option<String>; 5]> {
    Ok(db.prepare_cached(
        "SELECT see_also,source_refs,artifact,verification,extensions FROM memories WHERE id=?1"
    )?.query_row([id], |row| Ok([
        row.get::<_, Option<String>>(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?
    ])).optional()?.unwrap_or_default())
}

fn json<'a>(row: &'a Row<'_>, name: &str) -> Result<&'a str> {
    Ok(row.get_ref(name)?.as_str()?)
}

pub(super) const FIELDS: &str =
    "id, user, updated_at, deleted, kind, tags, title, content, payload_user, payload_updated_at,
            computer, project, created_at, parent_id, importance, device, modified_by, emotion,
            supersedes, superseded_by, see_also, memory_contract, summary, source_refs,
            valid_until, review_at, artifact, verification, extensions";

pub(super) fn read(db: &Connection, id: &str) -> Result<Option<LocalRecord>> {
    let mut query = db.prepare_cached(&format!("SELECT {FIELDS} FROM memories WHERE id=?1"))?;
    let mut rows = query.query([id])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    decode(row)
}

pub(super) fn decode(row: &Row<'_>) -> Result<Option<LocalRecord>> {
    let deleted = row.get::<_, u8>("deleted")?;
    ensure!(deleted <= 1, "invalid deletion flag");
    let Some(content) = row.get("content")? else {
        ensure!(
            deleted == 1
                && row.get_ref("payload_user")?.as_str_or_null()?.is_none()
                && row
                    .get_ref("payload_updated_at")?
                    .as_str_or_null()?
                    .is_none(),
            "incomplete structured record"
        );
        return Ok(None);
    };
    let emotion = row.get::<_, f64>("emotion")?;
    ensure!(
        emotion.is_finite() && f64::from(emotion as f32) == emotion,
        "invalid stored emotion"
    );
    let metadata = MemoryMeta {
        memory_contract: row.get("memory_contract")?,
        summary: row.get("summary")?,
        source_refs: serde_json::from_str(json(row, "source_refs")?)?,
        valid_until: row.get("valid_until")?,
        review_at: row.get("review_at")?,
        artifact: row
            .get_ref("artifact")?
            .as_str_or_null()?
            .map(serde_json::from_str)
            .transpose()?,
        verification: row
            .get_ref("verification")?
            .as_str_or_null()?
            .map(serde_json::from_str)
            .transpose()?,
    };
    let payload = PayloadV2 {
        kind: row.get("kind")?,
        tags: row.get("tags")?,
        title: row.get("title")?,
        content,
        user: row.get("payload_user")?,
        updated_at: row.get("payload_updated_at")?,
        computer: row.get("computer")?,
        project: row.get("project")?,
        created_at: row.get("created_at")?,
        parent_id: row.get("parent_id")?,
        importance: row.get("importance")?,
        device: row.get("device")?,
        modified_by: row.get("modified_by")?,
        emotion: emotion as f32,
        supersedes: row.get("supersedes")?,
        superseded_by: row.get("superseded_by")?,
        see_also: serde_json::from_str(json(row, "see_also")?)?,
        metadata,
        unknown_fields: serde_json::from_str(json(row, "extensions")?)?,
    };
    Ok(Some(LocalRecord {
        id: row.get("id")?,
        user: row.get("user")?,
        updated_at: row.get("updated_at")?,
        deleted: deleted == 1,
        payload,
    }))
}

#[path = "sync/structured_capture.rs"]
mod structured_capture;
