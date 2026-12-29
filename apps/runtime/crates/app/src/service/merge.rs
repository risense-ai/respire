use std::collections::{HashMap, HashSet};

use anyhow::{anyhow, bail, Result};

use super::{prepare_local_artifact, resolve_prefix};
use crate::memory::search::Embedder;
use crate::transport::local::{LocalStore, LocalRecord};
use crate::{MemoryEntry, MemoryTransport};

/// Replace the selected entries atomically. Surviving children keep the existing
/// promotion semantics: skip merged ancestors, rather than attach to the new row.
/// CLI inherits the first source's importance; App preserves the request's value.
pub fn merge_entries<E: Embedder>(
    store: &LocalStore, embedder: &E, entry: &mut MemoryEntry,
    ids: &[String], explicit_parent: &str, inherit_importance: bool,
) -> Result<Vec<String>> {
    merge_entries_with_metadata(store, embedder, entry, ids, explicit_parent, inherit_importance, None)
}

pub fn merge_entries_with_metadata<E: Embedder>(
    store: &LocalStore, embedder: &E, entry: &mut MemoryEntry,
    ids: &[String], explicit_parent: &str, inherit_importance: bool,
    metadata: Option<&super::MetadataPatch>,
) -> Result<Vec<String>> {
    Ok(merge_entries_with_metadata_revision(store, Some(embedder), entry, ids, explicit_parent,
        inherit_importance, metadata, |_, _, _| Ok(()))?.0)
}

pub fn merge_entries_with_metadata_revision(
    store: &LocalStore,
    embedder: Option<&dyn Embedder>,
    entry: &mut MemoryEntry,
    ids: &[String],
    explicit_parent: &str,
    inherit_importance: bool,
    metadata: Option<&super::MetadataPatch>,
    validate: impl FnOnce(&MemoryEntry, &[LocalRecord], &HashSet<String>) -> Result<()>,
) -> Result<(Vec<String>, Option<String>)> {
    store.write_transaction(|| {
        let all = store.entry_records(true)?;
        let catalog: Vec<_> = all.iter().map(|row| row.memory.clone()).collect();
        let by_id: HashMap<&str, &LocalRecord> =
            all.iter().map(|row| (row.entry.id.as_str(), row)).collect();
        if by_id.contains_key(entry.id.as_str()) {
            bail!("merge replacement id already exists: {}", entry.id);
        }
        let mut selected = HashSet::new();
        let mut resolved = Vec::new();
        for id in ids {
            let full = match by_id.get(id.as_str()).filter(|row| !row.memory.deleted) {
                Some(row) => row.entry.id.clone(),
                None => resolve_prefix(&catalog, id)?,
            };
            if selected.insert(full.clone()) {
                resolved.push(full);
            }
        }
        let first = resolved
            .first()
            .ok_or_else(|| anyhow!("merge needs at least one live entry"))?;
        let source = by_id
            .get(first.as_str())
            .ok_or_else(|| anyhow!("missing merge source"))?;
        // Select once. An empty parent is a valid root, not an uninitialized value.
        let mut parents = SurvivingParents {
            by_id: &by_id,
            selected: &selected,
            cache: HashMap::new(),
        };
        let final_parent = if explicit_parent.is_empty() {
            parents.resolve(&source.entry.parent_id)?
        } else {
            let full = resolve_prefix(&catalog, explicit_parent)?;
            if selected.contains(&full) {
                bail!("merge parent is also a merge target: {full}");
            }
            full
        };

        let mut moves = Vec::new();
        for row in all
            .iter()
            .filter(|row| !row.memory.deleted && !selected.contains(&row.entry.id))
        {
            if selected.contains(&row.entry.parent_id) {
                moves.push((row, parents.resolve(&row.entry.parent_id)?));
            }
        }
        // Validate the resulting ancestry, including promoted children. Existing
        // broken ancestry must fail before any write, not silently become a root.
        let projected: HashMap<&str, &str> = moves
            .iter()
            .map(|(row, parent)| (row.entry.id.as_str(), parent.as_str()))
            .collect();
        let mut checked = HashSet::new();
        for start in std::iter::once(final_parent.as_str())
            .chain(moves.iter().map(|(row, _)| row.entry.id.as_str()))
        {
            validate_chain(start, &by_id, &selected, &projected, &mut checked)?;
        }

        entry.parent_id = final_parent;
        if inherit_importance {
            entry.importance = source.entry.importance.clone();
        }
        let selected_entries = resolved.iter().map(|id| {
            Ok(&by_id.get(id.as_str()).copied().ok_or_else(|| anyhow!("missing merge source"))?.entry)
        }).collect::<Result<Vec<_>>>()?;
        for old in &selected_entries { crate::metadata_gate::ensure_write(store, old)?; }
        if selected_entries.iter().any(|old| old.metadata.memory_contract == 1) || entry.metadata.memory_contract == 1 || metadata.is_some() {
            let kind = &selected_entries[0].kind;
            anyhow::ensure!(entry.kind == *kind && selected_entries.iter().all(|old| old.kind == *kind),
                crate::metadata_gate::WriteError::InvalidMetadata("merge requires the same kind"));
            entry.metadata.memory_contract = 1;
            entry.metadata.verification = None;
            entry.metadata.summary = None;
            let mut refs = std::collections::BTreeMap::<String, crate::memory::model::SourceRef>::new();
            for source in selected_entries.iter().flat_map(|old| &old.metadata.source_refs) {
                if let Some(previous) = refs.get_mut(&source.id) {
                    anyhow::ensure!(previous.revision == source.revision, crate::metadata_gate::WriteError::InvalidMetadata("merge source revision conflict"));
                    previous.required |= source.required;
                } else { refs.insert(source.id.clone(), source.clone()); }
            }
            entry.metadata.source_refs = refs.into_values().collect();
            entry.metadata.valid_until = selected_entries.iter().filter_map(|old| old.metadata.valid_until.as_ref()).min().cloned();
            entry.metadata.review_at = selected_entries.iter().filter_map(|old| old.metadata.review_at.as_ref()).min().cloned();
            let artifact = &selected_entries[0].metadata.artifact;
            if metadata.and_then(|patch| patch.artifact.as_ref()).is_none() {
                anyhow::ensure!(selected_entries.iter().all(|old| old.metadata.artifact == *artifact),
                    crate::metadata_gate::WriteError::InvalidMetadata("merge artifacts differ; explicitly select the final artifact"));
            }
            entry.metadata.artifact = artifact.clone();
        }
        if let Some(patch) = metadata { patch.apply(&mut entry.metadata); }
        crate::metadata_gate::ensure_write(store, entry)?;
        crate::metadata_gate::ensure_sources(store, entry)?;
        let mut links: std::collections::BTreeSet<_> = entry.see_also.iter().cloned().collect();
        let mut replaces = std::collections::BTreeSet::new();
        if !entry.supersedes.is_empty() { replaces.insert(entry.supersedes.clone()); }
        for old in &selected_entries {
            links.extend(old.see_also.iter().filter(|id| !selected.contains(*id)).cloned());
            if !old.supersedes.is_empty() && !selected.contains(&old.supersedes) { replaces.insert(old.supersedes.clone()); }
        }
        anyhow::ensure!(replaces.len() <= 1, "merge would combine distinct supersedes chains");
        entry.supersedes = replaces.into_iter().next().unwrap_or_default();
        entry.see_also = links.into_iter().collect();
        let linked: HashSet<_> = entry.see_also.iter().map(String::as_str).collect();
        // Collapsing nonadjacent versions must not close a replacement cycle.
        let mut cursor = entry.supersedes.clone();
        let mut seen = HashSet::new();
        while !cursor.is_empty() {
            anyhow::ensure!(cursor != entry.id && seen.insert(cursor.clone()),
                "merge would create a supersedes cycle");
            let Some(row) = by_id.get(cursor.as_str()).filter(|row| !row.memory.deleted) else { break };
            cursor = row.entry.supersedes.clone();
            if selected.contains(&cursor) { cursor = entry.id.clone(); }
        }
        for (row, _) in &moves {
            crate::metadata_gate::ensure_write(store, &row.entry)?;
        }
        let mut successors = HashSet::new();
        for row in all.iter().filter(|row| !row.memory.deleted && !selected.contains(&row.entry.id)) {
            let current = &row.entry;
            if selected.contains(&current.supersedes) {
                successors.insert(row.entry.id.clone());
            }
            if selected.contains(&current.supersedes) || selected.contains(&current.superseded_by)
                || current.see_also.iter().any(|id| selected.contains(id)) {
                crate::metadata_gate::ensure_write(store, &current)?;
            }
        }
        anyhow::ensure!(successors.len() <= 1, "merge would combine competing active replacements");
        entry.superseded_by = successors.into_iter().next().unwrap_or_default();
        validate(entry, &all, &selected)?;
        let record_revision = if entry.metadata.memory_contract == 1 {
            let validated: serde_json::Value = crate::core_sdk::execute("memory_metadata_validate", serde_json::json!({"entry":entry}))?;
            let revision = validated["record_revision"].as_str().ok_or_else(|| anyhow!("Core omitted record_revision"))?;
            crate::memory::model::metadata::validate_revision(revision)?;
            Some(revision.to_owned())
        } else { None };
        let artifact = embedder.map(|provider| prepare_local_artifact(provider, entry)).transpose()?;
        store.put_entry(entry, &entry.user, &entry.updated_at, false, None,
            artifact.as_deref().unwrap_or(&[]))?;
        for row in all.iter().filter(|row| !row.memory.deleted && !selected.contains(&row.entry.id)) {
            let current = &row.entry;
            let parent = projected.get(current.id.as_str());
            let relink = selected.contains(&current.supersedes) || selected.contains(&current.superseded_by)
                || current.see_also.iter().any(|id| selected.contains(id));
            let replaces = current.id == entry.supersedes;
            let links = linked.contains(current.id.as_str());
            if parent.is_none() && !relink && !replaces && !links { continue; }
            let mut updated = current.clone();
            if let Some(parent) = parent { updated.parent_id = (*parent).to_owned(); }
            if relink {
                if selected.contains(&updated.supersedes) { updated.supersedes = entry.id.clone(); }
                if selected.contains(&updated.superseded_by) { updated.superseded_by = entry.id.clone(); }
                updated.see_also = updated.see_also.iter().map(|id| if selected.contains(id) { entry.id.clone() } else { id.clone() })
                    .collect::<std::collections::BTreeSet<_>>().into_iter().collect();
            }
            if replaces { updated.superseded_by = entry.id.clone(); }
            if links && !updated.see_also.contains(&entry.id) { updated.see_also.push(entry.id.clone()); }
            updated.modified_by = super::device_tag();
            updated.updated_at = store.edit_stamp(&updated.id)?;
            crate::metadata_gate::ensure_write(store, &updated)?;
            store.put_entry(&updated, &row.memory.user, &updated.updated_at, false,
                Some(row.version), &row.memory.local_artifact)?;
        }
        for id in &resolved {
            if !store.forget(id)? {
                bail!("merge source was not deleted: {id}");
            }
        }
        Ok((resolved, record_revision))
    })
}

struct SurvivingParents<'a> {
    by_id: &'a HashMap<&'a str, &'a LocalRecord>,
    selected: &'a HashSet<String>,
    cache: HashMap<String, String>,
}

impl SurvivingParents<'_> {
    fn resolve(&mut self, start: &str) -> Result<String> {
        let mut current = start.to_owned();
        let mut path = HashSet::new();
        while !current.is_empty() {
            if let Some(parent) = self.cache.get(&current) {
                current = parent.clone();
                break;
            }
            if !path.insert(current.clone()) {
                bail!("cycle in merge ancestry: {current}");
            }
            let row = self
                .by_id
                .get(current.as_str())
                .filter(|row| !row.memory.deleted)
                .ok_or_else(|| anyhow!("missing or deleted merge ancestor: {current}"))?;
            if !self.selected.contains(&current) {
                break;
            }
            current = row.entry.parent_id.clone();
        }
        for id in path {
            if self.selected.contains(&id) {
                self.cache.insert(id, current.clone());
            }
        }
        Ok(current)
    }
}

fn validate_chain<'a>(
    start: &'a str,
    by_id: &HashMap<&'a str, &'a LocalRecord>,
    selected: &HashSet<String>,
    projected: &HashMap<&'a str, &'a str>,
    checked: &mut HashSet<&'a str>,
) -> Result<()> {
    let mut current = start;
    let mut path = HashSet::new();
    while !current.is_empty() && !checked.contains(current) {
        if !path.insert(current) {
            bail!("cycle in merged tree: {current}");
        }
        let row = by_id
            .get(current)
            .filter(|row| !row.memory.deleted && !selected.contains(current))
            .ok_or_else(|| anyhow!("missing or deleted merged parent: {current}"))?;
        current = projected
            .get(current)
            .copied()
            .unwrap_or(&row.entry.parent_id);
    }
    checked.extend(path);
    Ok(())
}

#[cfg(test)]
mod tests;
