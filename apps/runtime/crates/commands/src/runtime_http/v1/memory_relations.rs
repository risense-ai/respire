//! Maintain reverse edges in the memory-and-receipt publication transaction.
use anyhow::{ensure, Result};
use respire_app::metadata_gate::WriteError;
use respire_app::{
    transport::local::LocalStore, MemoryEngine, MemoryEntry, MemoryTransport, SessionKeys,
};
use std::collections::BTreeSet;

pub(in crate::runtime_http::v1) fn update(
    keys: &SessionKeys,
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
    ensure!(
        entry.importance == "important"
            || (entry.supersedes.is_empty() && entry.superseded_by.is_empty() && links.is_empty()),
        WriteError::InvalidMetadata("associations require important memory")
    );
    if old_supersedes == entry.supersedes && old_links == links {
        return Ok(());
    }
    respire_app::core_sdk::require_associations()?;
    let rows = store.all(false)?;
    let mut found = BTreeSet::new();
    for row in rows.iter().filter(|row| row.id != entry.id) {
        let mut other = MemoryEngine::open(keys, row)?;
        ensure!(
            entry.supersedes.is_empty() || other.supersedes != entry.supersedes,
            WriteError::InvalidMetadata("memory already has an active replacement")
        );
        let target = row.id.as_str();
        let mut changed = false;
        if target == old_supersedes
            && old_supersedes != entry.supersedes
            && other.superseded_by == entry.id
        {
            other.superseded_by.clear();
            changed = true;
        }
        if target == entry.supersedes {
            ensure!(
                other.importance == "important",
                WriteError::InvalidMetadata("cannot supersede diary memory")
            );
            other.superseded_by = entry.id.clone();
            found.insert(target);
            changed = true;
        }
        if old_links.contains(target) && !links.contains(target) {
            other.see_also.retain(|id| *id != entry.id);
            changed = true;
        }
        if links.contains(target) {
            ensure!(
                other.importance == "important",
                WriteError::InvalidMetadata("cannot link diary memory")
            );
            if !other.see_also.contains(&entry.id) {
                other.see_also.push(entry.id.clone());
                changed = true;
            }
            found.insert(target);
        }
        if changed {
            respire_app::metadata_gate::ensure_write(store, &other)?;
            let sealed =
                MemoryEngine::reseal_edges(keys, row, &store.edit_stamp(target)?, |payload| {
                    payload.superseded_by = other.superseded_by;
                    payload.see_also = other.see_also;
                    payload.modified_by = respire_app::service::device_tag();
                })?;
            ensure!(store.put(&sealed)?, "association target was not saved");
        }
    }
    ensure!(
        links.iter().all(|id| found.contains(id))
            && (entry.supersedes.is_empty() || found.contains(entry.supersedes.as_str())),
        WriteError::InvalidMetadata("association target is missing")
    );
    Ok(())
}
