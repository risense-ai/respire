//! Maintain reverse edges in the memory-and-receipt publication transaction.
use anyhow::{ensure, Result};
use respire_app::metadata_gate::WriteError;
use respire_app::{
    transport::local::LocalStore, MemoryEntry,
};
use std::collections::BTreeSet;

pub(in crate::runtime_http::v1) fn validate<'a>(entry: &MemoryEntry,
    rows: impl Iterator<Item = &'a respire_app::transport::local::LocalRecord>) -> Result<()> {
    ensure!(entry.importance == "important" || (entry.supersedes.is_empty()
        && entry.superseded_by.is_empty() && entry.see_also.is_empty()),
        WriteError::InvalidMetadata("associations require important memory"));
    if entry.supersedes.is_empty() && entry.see_also.is_empty() { return Ok(()); }
    respire_app::core_sdk::require_associations()?;
    let links: BTreeSet<_> = entry.see_also.iter().map(String::as_str).collect();
    let mut found = BTreeSet::new();
    for row in rows.filter(|row| row.entry.id != entry.id) {
        ensure!(entry.supersedes.is_empty() || row.entry.supersedes != entry.supersedes,
            WriteError::InvalidMetadata("memory already has an active replacement"));
        let id = row.entry.id.as_str();
        if id == entry.supersedes || links.contains(id) {
            ensure!(row.entry.importance == "important",
                WriteError::InvalidMetadata("cannot associate diary memory"));
            found.insert(id);
        }
    }
    ensure!(links.iter().all(|id| found.contains(id))
        && (entry.supersedes.is_empty() || found.contains(entry.supersedes.as_str())),
        WriteError::InvalidMetadata("association target is missing"));
    Ok(())
}

pub(in crate::runtime_http::v1) fn update(
    store: &LocalStore,
    entry: &MemoryEntry,
    previous: Option<&MemoryEntry>,
) -> Result<()> {
    let old_supersedes = previous
        .map(|old| old.supersedes.as_str())
        .unwrap_or_default();
    let old_links: BTreeSet<_> = previous
        .into_iter()
        .flat_map(|old| &old.see_also)
        .map(String::as_str)
        .collect();
    let links: BTreeSet<_> = entry.see_also.iter().map(String::as_str).collect();
    if old_supersedes == entry.supersedes && old_links == links {
        ensure!(entry.importance == "important" || (entry.supersedes.is_empty()
            && entry.superseded_by.is_empty() && links.is_empty()),
            WriteError::InvalidMetadata("associations require important memory"));
        return Ok(());
    }
    if entry.supersedes.is_empty() && links.is_empty() { respire_app::core_sdk::require_associations()?; }
    let rows = store.entry_records(false)?;
    validate(entry, rows.iter())?;
    for row in rows.iter().filter(|row| row.entry.id != entry.id &&
        (row.entry.id == old_supersedes || row.entry.id == entry.supersedes ||
            old_links.contains(row.entry.id.as_str()) || links.contains(row.entry.id.as_str()))) {
        let mut other = row.entry.clone();
        let target = row.entry.id.as_str();
        let mut changed = false;
        if target == old_supersedes
            && old_supersedes != entry.supersedes
            && other.superseded_by == entry.id
        {
            other.superseded_by.clear();
            changed = true;
        }
        if target == entry.supersedes {
            other.superseded_by = entry.id.clone();
            changed = true;
        }
        if old_links.contains(target) && !links.contains(target) {
            other.see_also.retain(|id| *id != entry.id);
            changed = true;
        }
        if links.contains(target) {
            if !other.see_also.contains(&entry.id) {
                other.see_also.push(entry.id.clone());
                changed = true;
            }
        }
        if changed {
            respire_app::metadata_gate::ensure_write(store, &other)?;
            other.updated_at = store.edit_stamp(target)?;
            other.modified_by = respire_app::service::device_tag();
            store.put_entry(&other, &row.memory.user, &other.updated_at, false,
                Some(row.version), &row.memory.local_artifact)?;
        }
    }
    Ok(())
}
