//! Keyless operations on the selected local library.
use crate::{
    metadata_gate,
    transport::local::{LocalStore, MemorySourceChanged},
    MemoryEntry,
};
use anyhow::{ensure, Result};
use respire_protocol::LocalRecord;

pub fn read(store: &LocalStore, id: &str) -> Result<Option<MemoryEntry>> {
    store
        .read_record(id)?
        .filter(|row| !row.deleted)
        .map(|row| row.payload.into_entry(row.id).map_err(anyhow::Error::msg))
        .transpose()
}

pub fn create(store: &LocalStore, entry: &MemoryEntry, admit: impl FnOnce() -> bool) -> Result<()> {
    let revision = store.memory_revision()?;
    ensure!(
        store.updated_at_of(&entry.id)?.is_none(),
        MemorySourceChanged
    );
    metadata_gate::ensure_write(store, entry)?;
    metadata_gate::ensure_sources(store, entry)?;
    let record = LocalRecord::from_entry(entry, &entry.user);
    ensure!(admit(), "memory commit was not admitted");
    store.put_record_checked(&record, &revision)
}

pub fn update(
    store: &LocalStore,
    id: &str,
    edit: impl FnOnce(&mut MemoryEntry) -> Result<()>,
) -> Result<Option<MemoryEntry>> {
    change(store, id, false, edit, || true)
}

pub fn restore(
    store: &LocalStore,
    id: &str,
    admit: impl FnOnce() -> bool,
) -> Result<Option<MemoryEntry>> {
    change(
        store,
        id,
        true,
        |entry| {
            entry.modified_by = super::device_tag();
            Ok(())
        },
        admit,
    )
}

fn change(
    store: &LocalStore,
    id: &str,
    restoring: bool,
    edit: impl FnOnce(&mut MemoryEntry) -> Result<()>,
    admit: impl FnOnce() -> bool,
) -> Result<Option<MemoryEntry>> {
    let revision = store.memory_revision()?;
    let Some(record) = store.read_record(id)? else {
        return Ok(None);
    };
    if record.deleted && !restoring {
        return Ok(None);
    }
    let raw_kind = record.payload.kind.clone();
    let raw_tags = record.payload.tags.clone();
    let mut entry = record
        .payload
        .into_entry(record.id)
        .map_err(anyhow::Error::msg)?;
    if restoring && !record.deleted {
        return Ok(Some(entry));
    }
    let kind = entry.kind;
    let tags = entry.tags.clone();
    edit(&mut entry)?;
    ensure!(entry.id == id, "memory identity changed");
    entry.updated_at = store.edit_stamp(id)?;
    metadata_gate::ensure_write(store, &entry)?;
    metadata_gate::ensure_sources(store, &entry)?;
    let mut changed = LocalRecord::from_entry(&entry, &record.user);
    // Display normalizes historical kinds and splits tags, even on a title-only edit.
    if entry.kind == kind {
        changed.payload.kind = raw_kind;
    }
    if entry.tags == tags {
        changed.payload.tags = raw_tags;
    }
    ensure!(admit(), "memory commit was not admitted");
    store.put_record_checked(&changed, &revision)?;
    Ok(Some(entry))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keyless_edits_survive_reopen_and_purge_is_final() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("library.db");
        let store = LocalStore::open(&path)?;
        store.install_structured_source()?;
        let mut raw = LocalRecord {
            id: "future".into(),
            user: "route".into(),
            updated_at: "2024-01-01T00:00:00Z".into(),
            deleted: false,
            payload: serde_json::from_value(json!({
                "kind":" Context ", "tags":"a, b,,a ", "content":"x".repeat(501)+"tail", "title":"first",
                "user":"author", "updated_at":"inner", "computer":"host", "project":"", "created_at":"",
                "see_also":["a","b","a"], "future":{"field":[1,null,"1"]}
            }))?,
        };
        store.put_record(&raw)?;
        let rejected = update(&store, "future", |entry| {
            entry.title = "discarded".into();
            Ok(())
        });
        assert!(rejected.is_err_and(|err| err.to_string().contains("unsupported_metadata")));
        let original = store.read_record("future")?.unwrap();
        assert_eq!(original.payload.title, "first");
        assert_eq!(original.payload.unknown_fields, raw.payload.unknown_fields);
        raw.id = "child".into();
        raw.payload.unknown_fields.clear();
        store.put_record(&raw)?;
        let mut parent = read(&store, "child")?.unwrap();
        parent.id = "parent".into();
        assert!(create(&store, &parent, || false).is_err());
        assert!(read(&store, "parent")?.is_none());
        create(&store, &parent, || true)?;
        assert!(create(&store, &parent, || true).is_err());
        update(&store, "child", |entry| {
            entry.title = "second".into();
            Ok(())
        })?;
        store.write_transaction(|| super::super::reparent(&store, "child", "parent"))?;
        assert!(super::super::reparent(&store, "parent", "child").is_err());
        assert!(store.forget_memory_exact("child")?);
        assert!(read(&store, "child")?.is_none());
        drop(store);
        let store = LocalStore::open_existing(&path)?;
        assert!(restore(&store, "child", || false).is_err());
        let restored = restore(&store, "child", || true)?.unwrap();
        assert_eq!(restored.parent_id, "parent");
        assert_eq!(restored.title, "second");
        assert_eq!(restored.content, raw.payload.content);
        let current = store.read_record("child")?.unwrap();
        assert_eq!(current.user, "route");
        assert_eq!(current.payload.user, "author");
        assert_eq!(current.payload.kind, raw.payload.kind);
        assert_eq!(current.payload.tags, raw.payload.tags);
        assert_eq!(current.payload.see_also, raw.payload.see_also);
        assert_eq!(current.payload.unknown_fields, raw.payload.unknown_fields);
        assert!(store.purge_memory_exact("child")?);
        let revision = store.memory_revision()?;
        assert!(store.purge_memory_exact("child")?);
        assert!(restore(&store, "child", || true)?.is_none());
        assert_eq!(store.memory_revision()?, revision);
        assert!(store.outgoing()?.is_empty());
        assert!(store.witness_verify()?.intact);
        Ok(())
    }
}
