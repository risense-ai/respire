//! Explicit association edits share the local entry transaction.
use super::{device_tag, prepare_local_artifact, resolve_prefix};
use crate::memory::search::Embedder;
use crate::transport::local::{LocalStore, LocalRecord};
use crate::{MemoryEntry, StoredMemory};
use anyhow::{ensure, Context, Result};
use std::collections::{BTreeMap, HashSet};

pub fn store_related<E: Embedder>(
    store: &LocalStore,
    embedder: &E,
    entry: &mut MemoryEntry,
    supersedes: Option<&str>,
    see_also: &[String],
) -> Result<StoredMemory> {
    crate::core_sdk::require_associations()?;
    ensure!(
        entry.importance == "important",
        "associations require important memory"
    );
    store.write_transaction(|| {
        let all = store.entry_records(false)?;
        let catalog: Vec<_> = all.iter().map(|row| row.memory.clone()).collect();
        ensure!(
            !all.iter().any(|r| r.entry.id == entry.id),
            "association replacement already exists"
        );
        let mut edits = BTreeMap::<String, (&LocalRecord, MemoryEntry)>::new();
        if let Some(old) = supersedes {
            let old = resolve_prefix(&catalog, old)?;
            ensure!(old != entry.id, "cannot supersede itself");
            let row = all
                .iter()
                .find(|r| r.entry.id == old)
                .context("missing superseded memory")?;
            let mut previous = row.entry.clone();
            if previous.importance != "important" {
                return Err(crate::input_error::InputError("cannot supersede diary memory".into()).into());
            }
            ensure!(
                !all.iter()
                    .filter(|r| r.entry.id != entry.id)
                    .any(|r| r.entry.supersedes == old),
                "memory already has an active replacement"
            );
            let mut cursor = previous.supersedes.clone();
            let mut visited = HashSet::from([old.clone()]);
            while !cursor.is_empty() {
                ensure!(
                    cursor != entry.id && visited.insert(cursor.clone()),
                    "supersedes chain contains a cycle"
                );
                let Some(row) = all.iter().find(|r| r.entry.id == cursor) else {
                    break;
                };
                cursor = row.entry.supersedes.clone();
            }
            entry.supersedes = old.clone();
            previous.superseded_by = entry.id.clone();
            edits.insert(old, (row, previous));
        }
        let mut linked = std::collections::BTreeSet::new();
        for id in see_also {
            let full = resolve_prefix(&catalog, id)?;
            ensure!(full != entry.id, "cannot link itself");
            if !linked.insert(full.clone()) {
                continue;
            }
            let row = all
                .iter()
                .find(|r| r.entry.id == full)
                .context("missing association target")?;
            if !edits.contains_key(&full) {
                edits.insert(full.clone(), (row, row.entry.clone()));
            }
            let (_, other) = edits.get_mut(&full).context("missing association edit")?;
            if other.importance != "important" {
                return Err(crate::input_error::InputError("cannot link diary memory".into()).into());
            }
            if !other.see_also.contains(&entry.id) {
                other.see_also.push(entry.id.clone());
            }
        }
        entry.see_also = linked.into_iter().collect();
        crate::metadata_gate::ensure_write(store, entry)?;
        crate::metadata_gate::ensure_sources(store, entry)?;
        for (_, other) in edits.values() { crate::metadata_gate::ensure_write(store, other)?; }
        let artifact = prepare_local_artifact(embedder, entry)?;
        store.put_entry(entry, &entry.user, &entry.updated_at, false, None, &artifact)?;
        for (id, (row, other)) in edits {
            let mut updated = other;
            updated.updated_at = store.edit_stamp(&id)?;
            updated.modified_by = device_tag();
            store.put_entry(&updated, &row.memory.user, &updated.updated_at, false,
                Some(row.version), &row.memory.local_artifact)?;
        }
        Ok(store.entry_record(&entry.id)?.context("association entry missing")?.memory)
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
        entry.see_also = entry
            .see_also
            .iter()
            .filter_map(|id| ids.get(id).cloned())
            .collect();
        ensure!(
            entry.supersedes != entry.id && !entry.see_also.contains(&entry.id),
            "import contains a self association"
        );
        entry.superseded_by.clear();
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
        entry.superseded_by = replacements.get(&entry.id).cloned().unwrap_or_default();
    }
    Ok(())
}
