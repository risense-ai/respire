//! Shared frozen #365 inputs and outbox accounting for storage and HTTP probes.
use anyhow::Result;
use rusqlite::Connection;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub(super) fn queue_input(id: &str, version: usize, size: usize) -> Value {
    let stamp = format!("2025-01-01T00:00:00.{version:03}Z");
    let body = format!("{id}:{version:03}");
    json!({"id":id,"kind":"Context","tags":[],"title":"fixture",
        "content":body.clone()+&"x".repeat(size-body.len()),"user":"fixture","computer":"local",
        "project":"perf","created_at":"2025-01-01T00:00:00.000Z","updated_at":stamp,
        "emotion":-1.0,"parent_id":""})
}

pub(super) fn allocation(db: &Connection) -> Result<Value> {
    Ok(db.query_row(
        "SELECT page_count*page_size, freelist_count*page_size
        FROM pragma_page_count,pragma_page_size,pragma_freelist_count",
        [],
        |row| Ok(json!({"db_bytes":row.get::<_,i64>(0)?,"reusable_bytes":row.get::<_,i64>(1)?})),
    )?)
}

pub(super) fn inventory(db: &Connection) -> Result<Value> {
    let mut digest = Sha256::new();
    let mut statement = db.prepare("SELECT * FROM sync_outbox ORDER BY seq")?;
    let columns = statement.column_count();
    let mut rows = statement.query([])?;
    let mut count = 0;
    while let Some(row) = rows.next()? {
        for index in 0..columns {
            use rusqlite::types::ValueRef;
            match row.get_ref(index)? {
                ValueRef::Null => digest.update(b"N"),
                ValueRef::Integer(n) => {
                    digest.update(b"I");
                    digest.update(n.to_le_bytes());
                }
                ValueRef::Text(s) => {
                    digest.update(b"T");
                    digest.update((s.len() as u64).to_le_bytes());
                    digest.update(s);
                }
                ValueRef::Blob(bytes) => {
                    digest.update(b"B");
                    digest.update((bytes.len() as u64).to_le_bytes());
                    digest.update(bytes);
                }
                _ => anyhow::bail!("unexpected outbox column type"),
            }
        }
        count += 1;
    }
    let bytes: i64 = db.query_row(
        "SELECT coalesce(sum(payload),0) FROM dbstat WHERE name='sync_outbox'",
        [],
        |r| r.get(0),
    )?;
    Ok(json!({"history":count,"live_bytes":bytes,"digest":hex::encode(digest.finalize())}))
}
