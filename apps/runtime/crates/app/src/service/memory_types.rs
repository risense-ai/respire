// ── data shapes (CLI print and client serde share these) ──

#[derive(Debug, Serialize)]
pub struct StatusInfo {
    pub local_total: usize,
    pub local_alive: usize,
    pub remote_configured: bool,
    pub max_updated_at: Option<String>,
    pub data_dir: String,
}

#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub struct ScoredEntry {
    pub score: f32,
    pub entry: MemoryEntry,
}

#[derive(Debug, Serialize)]
pub struct EntryDetail {
    pub entry: MemoryEntry,
    pub ancestors: Vec<NodeRef>,
    pub children: Vec<ChildRef>,
}

#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub struct NodeRef {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Serialize)]
pub struct ChildRef {
    pub id: String,
    pub title: String,
    pub summary: String,
}

#[derive(Debug, Serialize)]
pub struct TreeNode {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub is_leaf: bool,
    /// Full descendant count (not truncated by depth — badge shows true size)
    pub descendants: usize,
    pub children: Vec<TreeNode>,
}

pub const DEFAULT_CANDIDATE_LIMIT: usize = 20;

fn default_candidate_limit() -> usize {
    DEFAULT_CANDIDATE_LIMIT
}

#[derive(Debug, Serialize, serde::Deserialize)]
pub struct CandidateReport {
    pub merge: Vec<ScoredEntry>,
    pub parent: Vec<ScoredEntry>,
    #[serde(default = "default_candidate_limit")]
    pub limit: usize,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub total_candidates: usize,
    #[serde(default)]
    pub next_offset: Option<usize>,
}

/// Outer None preserves a field; Some(None) explicitly clears it.
#[derive(Debug, Clone, Default)]
pub struct MetadataPatch {
    pub summary: Option<Option<String>>,
    pub source_refs: Option<Vec<crate::memory::model::SourceRef>>,
    pub valid_until: Option<Option<String>>,
    pub review_at: Option<Option<String>>,
    pub artifact: Option<Option<crate::memory::model::Artifact>>,
}

impl MetadataPatch {
    pub fn apply(&self, metadata: &mut crate::memory::model::MemoryMeta) {
        metadata.memory_contract = 1;
        if let Some(value) = &self.summary { metadata.summary = value.clone(); }
        if let Some(value) = &self.source_refs { metadata.source_refs = value.clone(); }
        if let Some(value) = &self.valid_until { metadata.valid_until = value.clone(); }
        if let Some(value) = &self.review_at { metadata.review_at = value.clone(); }
        if let Some(value) = &self.artifact { metadata.artifact = value.clone(); }
    }
}

#[derive(Debug, Clone, Default)]
pub struct CreateReq {
    pub metadata: crate::memory::model::MemoryMeta,
    pub content: String,
    pub title: String,
    pub tags: String,
    pub kind: String,
    pub project: String,
    pub computer: String,
    pub emotion: Option<f32>,
    pub parent: Option<String>,
    pub merge_ids: Option<Vec<String>>,
    pub merge_metadata: Option<MetadataPatch>,
    pub supersedes: Option<String>,
    pub see_also: Vec<String>,
    pub force: bool,
    /// importance (two-tier): important (main library) | trivial (diary); default trivial (normal retired)
    pub importance: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct SyncOutcome {
    pub pulled: usize,
    pub pushed: usize,
    pub remote_total: usize,
    pub remote_alive: usize,
    pub local_total: usize,
    pub local_alive: usize,
    pub converged: bool,
}

/// Filter out deleted and trivial entries before candidate readiness or scoring.
pub fn eligible_dedup_candidates(
    all: &[crate::memory::model::StoredMemory],
) -> Vec<crate::memory::model::StoredMemory> {
    all.iter()
        .filter(|m| !m.deleted && m.local_importance != "trivial")
        .cloned()
        .collect()
}

/// Store-candidate report shared by App and CLI, produced by the private Core.
pub fn candidate_report<E: crate::memory::search::Embedder>(
    keys: &crate::memory::SessionKeys,
    store: &LocalStore,
    embedder: &E,
    all: &[crate::memory::model::StoredMemory],
    content: &str,
) -> Result<CandidateReport> {
    candidate_report_for_model(keys, store, embedder.model_name(), all, content)
}

pub fn candidate_report_for_model(
    keys: &crate::memory::SessionKeys,
    store: &LocalStore,
    model: &str,
    all: &[crate::memory::model::StoredMemory],
    content: &str,
) -> Result<CandidateReport> {
    candidate_report_page_for_model(keys, store, model, all, content, DEFAULT_CANDIDATE_LIMIT, 0)
}

pub fn candidate_report_page_for_model(
    keys: &crate::memory::SessionKeys,
    store: &LocalStore,
    model: &str,
    all: &[crate::memory::model::StoredMemory],
    content: &str,
    limit: usize,
    offset: usize,
) -> Result<CandidateReport> {
    let query = MemoryQuery::new(content).limit(limit);
    let query_settings = crate::feedback::query_settings(store, &query, all)?;
    respire_core_sdk::execute(
        "candidate_report",
        serde_json::json!({
            "model": model,
            "snapshots": respire_crypto::engine::snapshots(keys, all)?,
            "content": content,
            "query_settings": query_settings,
            "limit": limit,
            "offset": offset,
        }),
    )
}

fn reparent_stored(
    keys: &SessionKeys,
    store: &LocalStore,
    id: &str,
    new_parent: &str,
) -> Result<(String, String)> {
    use crate::input_error::InputError;
    ensure!(id != new_parent, InputError("cannot attach to self".into()));
    store.with_reparent_child(id, |stored| {
        let mut seen = HashSet::from([stored.id.clone()]);
        let mut cursor = new_parent.to_owned();
        while !cursor.is_empty() {
            ensure!(seen.insert(cursor.clone()), InputError("cycle: new parent is a descendant of this entry".into()));
            cursor = store.active_parent_id(&cursor, &stored.user)?
                .ok_or_else(|| InputError(format!("no such entry: {cursor}")))?;
        }
        if store.is_plaintext() {
            let current = store.read_entry(keys, id)?.context("missing child")?;
            crate::metadata_gate::ensure_edit(store, &current.entry)?;
            ensure!(store.set_parent(id, new_parent)?, "child no longer live");
        } else {
            crate::metadata_gate::ensure_write(store, &MemoryEngine::open(keys, &stored)?)?;
            let stamp = store.edit_stamp(id)?;
            store.put(&MemoryEngine::reseal_parent(keys, &stored, new_parent, &stamp)?)?;
        }
        Ok((stored.id, new_parent.to_owned()))
    })
}

/// Exact-ID reparent without full-table scan or `#`/prefix resolution.
pub fn reparent_exact(
    keys: &SessionKeys,
    store: &LocalStore,
    stored: &crate::StoredMemory,
    new_parent: &str,
) -> Result<(String, String)> {
    ensure!(!stored.deleted, "cannot reparent deleted entry");
    reparent_stored(keys, store, &stored.id, new_parent)
}

/// Update the authoritative parent and keep the legacy encrypted payload in sync.
pub fn reparent(
    keys: &SessionKeys,
    store: &LocalStore,
    id_prefix: &str,
    new_parent: &str,
) -> Result<(String, String)> {
    let id = resolve_prefix(&store.all(true)?, id_prefix)?;
    reparent_stored(keys, store, &id, new_parent)
}

#[derive(Debug, Clone, Deserialize)]
pub struct ResortOp {
    pub id: String,
    pub parent: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ResortItem {
    pub id: String,
    pub short_id: String,
    pub parent_short_id: String,
    pub title: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ResortOutcome {
    pub moved: usize,
    pub applied: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counter: Option<String>,
    pub items: Vec<ResortItem>,
}

pub fn resort_from_store(
    store: &LocalStore,
    keys: Option<&SessionKeys>,
    ops: &[ResortOp],
    stamp: Option<&str>,
) -> Result<ResortOutcome> {
    if ops.is_empty() {
        return Err(crate::input_error::InputError(
            "spec has no ops (shape {\"ops\":[{\"id\":...,\"parent\":...}]})".into(),
        )
        .into());
    }
    let all = store.all(true)?;
    let mut parent_of: HashMap<String, String> = all
        .iter()
        .filter(|m| !m.deleted && !m.local_parent_id.is_empty())
        .map(|m| (m.id.clone(), m.local_parent_id.clone()))
        .collect();
    let mut resolved = Vec::with_capacity(ops.len());
    for (i, op) in ops.iter().enumerate() {
        let child = resolve_prefix(&all, &op.id)?;
        let parent = resolve_prefix(&all, &op.parent)?;
        if child == parent {
            return Err(crate::input_error::InputError(format!(
                "op#{i} cannot parent itself: {child}"
            ))
            .into());
        }
        let mut cursor = Some(parent.as_str());
        let mut steps = 0usize;
        while let Some(cur) = cursor {
            if cur == child {
                return Err(crate::input_error::InputError(format!(
                    "op#{i} cycle: new parent {} is a descendant of {}",
                    short_id(&parent),
                    short_id(&child)
                ))
                .into());
            }
            steps += 1;
            if steps > all.len() {
                break;
            }
            cursor = parent_of.get(cur).map(String::as_str);
        }
        parent_of.insert(child.clone(), parent.clone());
        let title = all
            .iter()
            .find(|m| m.id == child)
            .map(|m| m.local_title.clone())
            .unwrap_or_default();
        resolved.push((child, parent, title));
    }
    let applied = keys.is_some();
    let mut items = Vec::with_capacity(resolved.len());
    for (child, parent, title) in resolved {
        if let Some(session) = keys {
            reparent(session, store, &child, &parent)?;
        }
        items.push(ResortItem {
            short_id: short_id(&child),
            parent_short_id: short_id(&parent),
            id: child,
            title,
        });
    }
    let counter = if applied && !items.is_empty() {
        counter_reset(&maintenance_path(), stamp.unwrap_or_default())?;
        Some("reset".to_owned())
    } else {
        None
    };
    Ok(ResortOutcome {
        moved: items.len(),
        applied,
        counter,
        items,
    })
}

pub fn should_check_dedup_candidates(
    force: bool,
    has_merge_ids: bool,
    has_supersedes: bool,
    has_see_also: bool,
    importance: &str,
) -> bool {
    !force && !has_merge_ids && !has_supersedes && !has_see_also && importance != "trivial"
}

pub fn should_intercept_parent_candidates(parent: &str, has_parent_candidates: bool) -> bool {
    parent.trim().is_empty() && has_parent_candidates
}

#[cfg(test)]
mod dedup_gate_tests {
    use super::*;

    #[test]
    fn explicit_parent_does_not_skip_candidate_check() {
        assert!(should_check_dedup_candidates(false, false, false, false, "important"));
        assert!(!should_check_dedup_candidates(true, false, false, false, "important"));
        assert!(!should_check_dedup_candidates(false, true, false, false, "important"));
        assert!(!should_check_dedup_candidates(false, false, true, false, "important"));
        assert!(!should_check_dedup_candidates(false, false, false, true, "important"));
        assert!(!should_check_dedup_candidates(false, false, false, false, "trivial"));
        assert!(should_intercept_parent_candidates("", true));
        assert!(!should_intercept_parent_candidates("parent-123", true));
        assert!(!should_intercept_parent_candidates("", false));
    }
}

// ── accounts (no App state; session-level) ──

