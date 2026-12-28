//! Merge publication retains the existing promotion and relation semantics.
//! The REST receipt participates in the same transaction as the replacement.
use crate::metadata_gate::WriteError;
use crate::{
    service::local_memory,
    transport::local::{LocalStore, MemorySourceChanged},
    MemoryEntry,
};
use anyhow::{anyhow, bail, Result};
use respire_protocol::LocalRecord;
use std::collections::{HashMap, HashSet};

pub fn merge_entries(
    store: &LocalStore,
    entry: &mut MemoryEntry,
    ids: &[String],
    parent: &str,
    inherit_importance: bool,
    metadata: Option<&super::MetadataPatch>,
) -> Result<(Vec<String>, Option<String>)> {
    let revision = store.memory_revision()?;
    let mut resolved = Vec::with_capacity(ids.len());
    let mut seen = HashSet::new();
    for id in ids {
        let full = super::resolve_local_id(store, id)?;
        if seen.insert(full.clone()) {
            resolved.push(full);
        }
    }
    let parent = if parent.is_empty() {
        String::new()
    } else {
        super::resolve_local_id(store, parent)?
    };
    let record_revision = merge_exact(
        store,
        entry,
        &resolved,
        &revision,
        &parent,
        inherit_importance,
        metadata,
        |_, revision| Ok(revision.map(str::to_owned)),
    )?;
    Ok((resolved, record_revision))
}

pub fn merge_exact<T>(
    store: &LocalStore,
    entry: &mut MemoryEntry,
    ids: &[String],
    revision: &str,
    explicit_parent: &str,
    inherit_importance: bool,
    metadata: Option<&crate::service::MetadataPatch>,
    publish_receipt: impl FnOnce(&MemoryEntry, Option<&str>) -> Result<T>,
) -> Result<T> {
    store.write_transaction(|| {
        anyhow::ensure!(store.memory_revision()? == revision, MemorySourceChanged);
        if store.updated_at_of(&entry.id)?.is_some() {
            bail!("merge replacement id already exists: {}", entry.id);
        }
        let mut selected = HashSet::new();
        let mut selected_entries = Vec::new();
        for id in ids {
            if !selected.insert(id.clone()) {
                continue;
            }
            let opened = local_memory::read(store, id)?
                .ok_or_else(|| anyhow!("missing merge source: {id}"))?;
            crate::metadata_gate::ensure_write(store, &opened)?;
            selected_entries.push(opened);
        }
        let source = selected_entries
            .first()
            .ok_or_else(|| anyhow!("merge needs at least one live entry"))?;
        let parents: HashMap<_, _> = selected_entries
            .iter()
            .map(|old| (old.id.as_str(), old.parent_id.as_str()))
            .collect();
        let mut cache = HashMap::new();
        entry.parent_id = if explicit_parent.is_empty() {
            surviving_parent(&source.parent_id, &parents, &mut cache)?.to_owned()
        } else {
            anyhow::ensure!(
                !selected.contains(explicit_parent),
                "merge parent is also a merge target: {explicit_parent}"
            );
            explicit_parent.to_owned()
        };
        if inherit_importance {
            entry.importance.clone_from(&source.importance);
        }
        let mut moves = std::collections::BTreeMap::new();
        for old in &selected_entries {
            for child in store.children(&old.id)? {
                if !selected.contains(&child.id) {
                    moves.insert(child.id, surviving_parent(&old.id, &parents, &mut cache)?);
                }
            }
        }
        let mut checked = HashSet::new();
        for start in std::iter::once(&entry.parent_id).chain(moves.keys()) {
            validate_chain(store, start, &selected, &moves, &mut checked)?;
        }
        if selected_entries
            .iter()
            .any(|old| old.metadata.memory_contract == 1)
            || entry.metadata.memory_contract == 1
            || metadata.is_some()
        {
            let kind = &selected_entries[0].kind;
            anyhow::ensure!(
                entry.kind == *kind && selected_entries.iter().all(|old| old.kind == *kind),
                WriteError::InvalidMetadata("merge requires the same kind")
            );
            entry.metadata.memory_contract = 1;
            entry.metadata.verification = None;
            entry.metadata.summary = None;
            let mut refs =
                std::collections::BTreeMap::<String, crate::memory::model::SourceRef>::new();
            for source in selected_entries
                .iter()
                .flat_map(|old| &old.metadata.source_refs)
            {
                if let Some(previous) = refs.get_mut(&source.id) {
                    anyhow::ensure!(
                        previous.revision == source.revision,
                        WriteError::InvalidMetadata("merge source revision conflict")
                    );
                    previous.required |= source.required;
                } else {
                    refs.insert(source.id.clone(), source.clone());
                }
            }
            entry.metadata.source_refs = refs.into_values().collect();
            entry.metadata.valid_until = selected_entries
                .iter()
                .filter_map(|old| old.metadata.valid_until.as_ref())
                .min()
                .cloned();
            entry.metadata.review_at = selected_entries
                .iter()
                .filter_map(|old| old.metadata.review_at.as_ref())
                .min()
                .cloned();
            let artifact = &selected_entries[0].metadata.artifact;
            if metadata.and_then(|patch| patch.artifact.as_ref()).is_none() {
                anyhow::ensure!(
                    selected_entries
                        .iter()
                        .all(|old| old.metadata.artifact == *artifact),
                    WriteError::InvalidMetadata(
                        "merge artifacts differ; explicitly select the final artifact"
                    )
                );
            }
            entry.metadata.artifact = artifact.clone();
        }
        if let Some(patch) = metadata {
            patch.apply(&mut entry.metadata);
        }
        crate::metadata_gate::ensure_write(store, entry)?;
        crate::metadata_gate::ensure_sources(store, entry)?;
        let mut links = HashSet::new();
        entry.see_also.extend(
            selected_entries
                .iter()
                .flat_map(|old| old.see_also.iter().cloned()),
        );
        entry
            .see_also
            .retain(|id| !selected.contains(id) && links.insert(id.clone()));
        for old in &selected_entries {
            if !old.supersedes.is_empty() && !selected.contains(&old.supersedes) {
                anyhow::ensure!(
                    entry.supersedes.is_empty() || entry.supersedes == old.supersedes,
                    "merge would combine distinct supersedes chains"
                );
                entry.supersedes.clone_from(&old.supersedes);
            }
        }
        // Collapsing nonadjacent versions must not close a replacement cycle.
        let mut cursor = entry.supersedes.clone();
        let mut seen = HashSet::new();
        while !cursor.is_empty() {
            anyhow::ensure!(
                cursor != entry.id && seen.insert(cursor.clone()),
                "merge would create a supersedes cycle"
            );
            let Some(row) = local_memory::read(store, &cursor)? else {
                break;
            };
            cursor = row.supersedes;
            if selected.contains(&cursor) {
                cursor = entry.id.clone();
            }
        }
        // Follow the reverse edges maintained by relations::update.
        entry.superseded_by.clear();
        for old in &selected_entries {
            let id = &old.superseded_by;
            if id.is_empty() || selected.contains(id) {
                continue;
            }
            if let Some(next) = local_memory::read(store, id)? {
                anyhow::ensure!(
                    selected.contains(&next.supersedes),
                    "inconsistent merge successor"
                );
                anyhow::ensure!(
                    entry.superseded_by.is_empty() || entry.superseded_by == *id,
                    "merge would combine competing active replacements"
                );
                entry.superseded_by.clone_from(id);
            }
        }
        let validated: serde_json::Value = crate::core_sdk::execute(
            "memory_metadata_validate",
            serde_json::json!({"entry":entry}),
        )?;
        let record_revision = validated["record_revision"]
            .as_str()
            .ok_or_else(|| anyhow!("Core omitted record_revision"))?;
        crate::memory::model::metadata::validate_revision(record_revision)?;
        store.put_record(&LocalRecord::from_entry(entry, &entry.user))?;
        // A promoted child can also be a peer. Publish both changes in one version.
        let mut affected = moves.keys().collect::<std::collections::BTreeSet<_>>();
        affected.extend(&entry.see_also);
        if !entry.superseded_by.is_empty() {
            affected.insert(&entry.superseded_by);
        }
        if !entry.supersedes.is_empty() {
            affected.insert(&entry.supersedes);
        }
        for id in affected {
            let saved = local_memory::update(store, id, |other| {
                if let Some(parent) = moves.get(id) {
                    other.parent_id = (*parent).to_owned();
                }
                if redirect(other, &selected, &entry.id) {
                    other.modified_by = crate::service::device_tag();
                }
                Ok(())
            })?;
            anyhow::ensure!(saved.is_some(), "missing merge target: {id}");
        }
        for source in &selected_entries {
            let mut row = store.read_record(&source.id)?.ok_or(MemorySourceChanged)?;
            row.deleted = true;
            row.updated_at = store.edit_stamp(&source.id)?;
            store.put_record(&row)?;
        }
        super::update_relations(store, entry, None)?;
        publish_receipt(entry, Some(record_revision))
    })
}

fn redirect(other: &mut MemoryEntry, selected: &HashSet<String>, replacement: &str) -> bool {
    let mut changed = false;
    for edge in [&mut other.supersedes, &mut other.superseded_by] {
        if selected.contains(edge) {
            replacement.clone_into(edge);
            changed = true;
        }
    }
    let mut linked = other.see_also.iter().any(|id| id == replacement);
    other.see_also.retain_mut(|id| {
        if !selected.contains(id) {
            return true;
        }
        changed = true;
        if linked {
            return false;
        }
        replacement.clone_into(id);
        linked = true;
        true
    });
    changed
}

fn surviving_parent<'a>(
    mut current: &'a str,
    parents: &HashMap<&'a str, &'a str>,
    cache: &mut HashMap<&'a str, &'a str>,
) -> Result<&'a str> {
    let mut path = HashSet::new();
    while let Some(&parent) = parents.get(current) {
        if let Some(&resolved) = cache.get(current) {
            current = resolved;
            break;
        }
        anyhow::ensure!(path.insert(current), "cycle in merge ancestry: {current}");
        current = parent;
    }
    cache.extend(path.into_iter().map(|id| (id, current)));
    Ok(current)
}

fn validate_chain(
    store: &LocalStore,
    start: &str,
    selected: &HashSet<String>,
    moves: &std::collections::BTreeMap<String, &str>,
    checked: &mut HashSet<String>,
) -> Result<()> {
    let mut current = start.to_owned();
    let mut path = HashSet::new();
    while !current.is_empty() && !checked.contains(&current) {
        anyhow::ensure!(
            path.insert(current.clone()),
            "cycle in merged tree: {current}"
        );
        anyhow::ensure!(
            !selected.contains(&current),
            "deleted merged parent: {current}"
        );
        current = if let Some(parent) = moves.get(&current) {
            (*parent).to_owned()
        } else {
            store
                .read_record(&current)?
                .filter(|row| !row.deleted)
                .ok_or_else(|| anyhow!("missing or deleted merged parent: {current}"))?
                .payload
                .parent_id
        };
    }
    checked.extend(path);
    Ok(())
}

#[cfg(test)]
mod tests;
