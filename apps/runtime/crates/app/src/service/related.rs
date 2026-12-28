//! Maintain reverse edges in the memory-and-receipt publication transaction.
use crate::metadata_gate::WriteError;
use crate::{service::local_memory, transport::local::LocalStore, MemoryEntry};
use anyhow::{ensure, Result};
use std::collections::{BTreeMap, BTreeSet, HashSet};

pub fn update_relations(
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
    crate::core_sdk::require_associations()?;
    let mut targets = old_links.union(&links).copied().collect::<BTreeSet<_>>();
    targets.extend(
        [old_supersedes, &entry.supersedes]
            .into_iter()
            .filter(|id| !id.is_empty()),
    );
    for target in targets {
        let required = target == entry.supersedes || links.contains(target);
        let missing = WriteError::InvalidMetadata("association target is missing");
        ensure!(target != entry.id, missing);
        let Some(mut other) = local_memory::read(store, target)? else {
            ensure!(!required, missing);
            continue;
        };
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
            ensure!(
                !store
                    .incoming_links(target)?
                    .iter()
                    .any(|(id, replaces)| *replaces && id != &entry.id),
                WriteError::InvalidMetadata("memory already has an active replacement")
            );
            if other.superseded_by != entry.id {
                other.superseded_by.clone_from(&entry.id);
                changed = true;
            }
        }
        if old_links.contains(target)
            && !links.contains(target)
            && other.see_also.contains(&entry.id)
        {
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
        }
        if changed {
            let saved = local_memory::update(store, target, |current| {
                current.superseded_by = other.superseded_by;
                current.see_also = other.see_also;
                current.modified_by = crate::service::device_tag();
                Ok(())
            })?;
            ensure!(saved.is_some(), "association target was not saved");
        }
    }
    Ok(())
}

pub fn store_related(
    store: &LocalStore,
    entry: &mut MemoryEntry,
    supersedes: Option<&str>,
    see_also: &[String],
) -> Result<()> {
    store.write_transaction(|| {
        if let Some(id) = supersedes {
            entry.supersedes = super::resolve_local_id(store, id)?;
            let mut current = entry.supersedes.clone();
            let mut seen = HashSet::from([entry.id.clone()]);
            while !current.is_empty() {
                ensure!(
                    seen.insert(current.clone()),
                    "supersedes chain contains a cycle"
                );
                let Some(row) = local_memory::read(store, &current)? else {
                    break;
                };
                current = row.supersedes;
            }
        }
        entry.see_also = see_also
            .iter()
            .map(|id| super::resolve_local_id(store, id))
            .collect::<Result<BTreeSet<_>>>()?
            .into_iter()
            .collect();
        update_relations(store, entry, None).map_err(|error| {
            match error.downcast_ref::<WriteError>() {
                Some(WriteError::InvalidMetadata(message)) => {
                    crate::input_error::InputError(message.to_string()).into()
                }
                _ => error,
            }
        })?;
        local_memory::create(store, entry, || true)
    })
}

/// Minted-ID imports and subtree sharing must not link to unrelated local IDs.
pub fn remap_relations(
    entries: &mut [MemoryEntry],
    ids: &std::collections::HashMap<String, String>,
) -> Result<()> {
    for entry in entries.iter_mut() {
        entry.supersedes = ids.get(&entry.supersedes).cloned().unwrap_or_default();
        entry.superseded_by = ids.get(&entry.superseded_by).cloned().unwrap_or_default();
        // Collapse aliases created by content deduplication only. Repeated
        // references to the same original target retain their order and count.
        let mut originals = std::collections::HashMap::new();
        entry.see_also = entry
            .see_also
            .iter()
            .filter_map(|id| {
                let target = ids.get(id)?;
                (*originals.entry(target).or_insert(id) == id).then(|| target.clone())
            })
            .collect();
        ensure!(
            entry.supersedes != entry.id && !entry.see_also.contains(&entry.id),
            "import contains a self association"
        );
    }
    let mut replacements = BTreeMap::new();
    for entry in entries.iter() {
        if !entry.supersedes.is_empty() {
            ensure!(
                replacements
                    .insert(entry.supersedes.clone(), entry.id.clone())
                    .is_none(),
                "import has competing replacements"
            );
        }
    }
    for entry in entries.iter() {
        let mut cursor = entry.id.as_str();
        let mut seen = HashSet::new();
        while let Some(next) = replacements.get(cursor) {
            ensure!(
                seen.insert(cursor),
                "import supersedes chain contains a cycle"
            );
            cursor = next;
        }
    }
    for entry in entries.iter_mut() {
        let replacement = replacements.remove(&entry.id).unwrap_or_default();
        ensure!(
            entry.superseded_by.is_empty() || entry.superseded_by == replacement,
            "import contains inconsistent replacement links"
        );
        entry.superseded_by = replacement;
    }
    Ok(())
}
