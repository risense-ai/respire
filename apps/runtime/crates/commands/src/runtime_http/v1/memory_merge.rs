//! Merge publication retains the existing promotion and relation semantics.
//! The REST receipt participates in the same transaction as the replacement.
use anyhow::{anyhow, bail, Result};
use respire_app::metadata_gate::WriteError;
use respire_app::{
    transport::local::LocalStore, MemoryEngine, MemoryEntry, MemoryTransport, SessionKeys,
    StoredMemory,
};
use std::collections::{HashMap, HashSet};

pub(super) fn commit(
    keys: &SessionKeys,
    store: &LocalStore,
    entry: &mut MemoryEntry,
    ids: &[String],
    source_revisions: Option<&HashMap<String, String>>,
    explicit_parent: &str,
    inherit_importance: bool,
    metadata: Option<&respire_app::service::MetadataPatch>,
    publish_receipt: impl FnOnce(&MemoryEntry, Option<&str>) -> Result<serde_json::Value>,
) -> Result<serde_json::Value> {
    store.write_transaction(|| {
        let all = store.all(true)?;
        let by_id: HashMap<&str, &StoredMemory> =
            all.iter().map(|row| (row.id.as_str(), row)).collect();
        if by_id.contains_key(entry.id.as_str()) {
            bail!("merge replacement id already exists: {}", entry.id);
        }
        let mut selected = HashSet::new();
        let mut resolved = Vec::new();
        for id in ids {
            let source = by_id.get(id.as_str()).copied().filter(|row| !row.deleted)
                .ok_or_else(|| anyhow!("missing merge source: {id}"))?;
            if let Some(revs) = source_revisions {
                let expected_rev = revs
                    .get(&source.id)
                    .or_else(|| revs.get(id))
                    .ok_or(respire_app::transport::local::MemorySourceChanged)?;
                let opened = MemoryEngine::open(keys, source)?;
                anyhow::ensure!(
                    super::super::memory_review_gate::entry_record_revision(&opened, source)
                        == *expected_rev,
                    respire_app::transport::local::MemorySourceChanged
                );
            }
            if selected.insert(source.id.clone()) {
                resolved.push(source);
            }
        }
        let source = resolved
            .first()
            .copied()
            .ok_or_else(|| anyhow!("merge needs at least one live entry"))?;
        // Select once. An empty parent is a valid root, not an uninitialized value.
        let mut parents = SurvivingParents {
            by_id: &by_id,
            selected: &selected,
            cache: HashMap::new(),
        };
        let final_parent = if explicit_parent.is_empty() {
            parents.resolve(&source.local_parent_id)?
        } else {
            let full = by_id.get(explicit_parent).filter(|row| !row.deleted)
                .ok_or_else(|| anyhow!("missing merge parent"))?.id.clone();
            if selected.contains(&full) {
                bail!("merge parent is also a merge target: {full}");
            }
            full
        };

        let mut moves = Vec::new();
        for row in all
            .iter()
            .filter(|row| !row.deleted && !selected.contains(&row.id))
        {
            if selected.contains(&row.local_parent_id) {
                moves.push((row, parents.resolve(&row.local_parent_id)?));
            }
        }
        // Validate the resulting ancestry, including promoted children. Existing
        // broken ancestry must fail before any write, not silently become a root.
        let projected: HashMap<&str, &str> = moves
            .iter()
            .map(|(row, parent)| (row.id.as_str(), parent.as_str()))
            .collect();
        let mut checked = HashSet::new();
        for start in std::iter::once(final_parent.as_str())
            .chain(moves.iter().map(|(row, _)| row.id.as_str()))
        {
            validate_chain(start, &by_id, &selected, &projected, &mut checked)?;
        }

        entry.parent_id = final_parent;
        if inherit_importance {
            entry.importance = source.local_importance.clone();
        }
        let selected_entries = resolved.iter().map(|source| MemoryEngine::open(keys, source))
            .collect::<Result<Vec<_>>>()?;
        for old in &selected_entries { respire_app::metadata_gate::ensure_write(store, old)?; }
        if selected_entries.iter().any(|old| old.metadata.memory_contract == 1) || entry.metadata.memory_contract == 1 || metadata.is_some() {
            let kind = &selected_entries[0].kind;
            anyhow::ensure!(entry.kind == *kind && selected_entries.iter().all(|old| old.kind == *kind),
                WriteError::InvalidMetadata("merge requires the same kind"));
            entry.metadata.memory_contract = 1;
            entry.metadata.verification = None;
            entry.metadata.summary = None;
            let mut refs = std::collections::BTreeMap::<String, respire_app::memory::model::SourceRef>::new();
            for source in selected_entries.iter().flat_map(|old| &old.metadata.source_refs) {
                if let Some(previous) = refs.get_mut(&source.id) {
                    anyhow::ensure!(previous.revision == source.revision,
                        WriteError::InvalidMetadata("merge source revision conflict"));
                    previous.required |= source.required;
                } else { refs.insert(source.id.clone(), source.clone()); }
            }
            entry.metadata.source_refs = refs.into_values().collect();
            entry.metadata.valid_until = selected_entries.iter().filter_map(|old| old.metadata.valid_until.as_ref()).min().cloned();
            entry.metadata.review_at = selected_entries.iter().filter_map(|old| old.metadata.review_at.as_ref()).min().cloned();
            let artifact = &selected_entries[0].metadata.artifact;
            if metadata.and_then(|patch| patch.artifact.as_ref()).is_none() {
                anyhow::ensure!(selected_entries.iter().all(|old| old.metadata.artifact == *artifact),
                    WriteError::InvalidMetadata("merge artifacts differ; explicitly select the final artifact"));
            }
            entry.metadata.artifact = artifact.clone();
        }
        if let Some(patch) = metadata { patch.apply(&mut entry.metadata); }
        respire_app::metadata_gate::ensure_write(store, entry)?;
        respire_app::metadata_gate::ensure_sources(keys, store, entry)?;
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
        // Collapsing nonadjacent versions must not close a replacement cycle.
        let mut cursor = entry.supersedes.clone();
        let mut seen = HashSet::new();
        while !cursor.is_empty() {
            anyhow::ensure!(cursor != entry.id && seen.insert(cursor.clone()),
                "merge would create a supersedes cycle");
            let Some(row) = by_id.get(cursor.as_str()).filter(|row| !row.deleted) else { break };
            cursor = MemoryEngine::open(keys, row)?.supersedes;
            if selected.contains(&cursor) { cursor = entry.id.clone(); }
        }
        for (row, _) in &moves {
            respire_app::metadata_gate::ensure_write(store, &MemoryEngine::open(keys, row)?)?;
        }
        let mut successors = HashSet::new();
        for row in all.iter().filter(|row| !row.deleted && !selected.contains(&row.id)) {
            let current = MemoryEngine::open(keys, row)?;
            if selected.contains(&current.supersedes) {
                successors.insert(row.id.clone());
            }
            if selected.contains(&current.supersedes) || selected.contains(&current.superseded_by)
                || current.see_also.iter().any(|id| selected.contains(id)) {
                respire_app::metadata_gate::ensure_write(store, &current)?;
            }
        }
        anyhow::ensure!(successors.len() <= 1, "merge would combine competing active replacements");
        entry.superseded_by = successors.into_iter().next().unwrap_or_default();
        let validated: serde_json::Value = respire_app::core_sdk::execute(
            "memory_metadata_validate", serde_json::json!({"entry":entry}),
        )?;
        let record_revision = validated["record_revision"].as_str()
            .ok_or_else(|| anyhow!("Core omitted record_revision"))?;
        respire_app::memory::model::metadata::validate_revision(record_revision)?;
        let replacement = MemoryEngine::seal_for_indexing(keys, entry, &entry.user)?;
        for (row, parent) in moves {
            let moved =
                MemoryEngine::reseal_parent(keys, row, &parent, &store.edit_stamp(&row.id)?)?;
            if !store.put(&moved)? {
                bail!("merge child changed during write: {}", row.id);
            }
        }
        if !store.put(&replacement)? {
            bail!("merge replacement was not written: {}", entry.id);
        }
        // Read after parent edits so relation resealing cannot revert a reparent.
        for row in store.all(false)?.iter().filter(|r| r.id != entry.id && !selected.contains(&r.id)) {
            let current = MemoryEngine::open(keys,row)?;
            if selected.contains(&current.supersedes) || selected.contains(&current.superseded_by)
                || current.see_also.iter().any(|id| selected.contains(id)) {
                let updated = MemoryEngine::reseal_edges(keys,row,&store.edit_stamp(&row.id)?,|p| {
                    if selected.contains(&p.supersedes) { p.supersedes = entry.id.clone(); }
                    if selected.contains(&p.superseded_by) { p.superseded_by = entry.id.clone(); }
                    p.see_also = p.see_also.iter().map(|id| if selected.contains(id) { entry.id.clone() } else { id.clone() })
                        .collect::<std::collections::BTreeSet<_>>().into_iter().collect();
                    p.modified_by = respire_app::service::device_tag();
                })?;
                anyhow::ensure!(store.put(&updated)?, "merge association was not saved");
            }
        }
        for source in &resolved {
            if !store.forget(&source.id)? {
                bail!("merge source was not deleted: {}", source.id);
            }
        }
        crate::runtime_http::v1::writes::memory_fields::relations::update(keys, store, entry, None)?;
        publish_receipt(entry, Some(record_revision))
    })
}

struct SurvivingParents<'a> {
    by_id: &'a HashMap<&'a str, &'a StoredMemory>,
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
                .filter(|row| !row.deleted)
                .ok_or_else(|| anyhow!("missing or deleted merge ancestor: {current}"))?;
            if !self.selected.contains(&current) {
                break;
            }
            current = row.local_parent_id.clone();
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
    by_id: &HashMap<&'a str, &'a StoredMemory>,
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
            .filter(|row| !row.deleted && !selected.contains(current))
            .ok_or_else(|| anyhow!("missing or deleted merged parent: {current}"))?;
        current = projected
            .get(current)
            .copied()
            .unwrap_or(&row.local_parent_id);
    }
    checked.extend(path);
    Ok(())
}
