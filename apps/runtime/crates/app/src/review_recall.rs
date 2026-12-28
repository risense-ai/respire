//! Immutable owner-scoped inputs shared by command and HTTP recall.
use super::*;
use crate::core_sdk::ResidentLease;
use std::sync::Arc;

pub struct AuthorizedRecallSource {
    pub(crate) identity: Vec<u8>,
    pub(crate) revision: i64,
    pub(crate) lease: Arc<ResidentLease>,
    pub(crate) heat: HashMap<String, i64>,
    memory_revision: String,
    entries: HashMap<String, Arc<MemoryEntry>>,
    active_ids: Vec<String>,
    skill_ids: Vec<String>,
    pending: std::collections::HashSet<String>,
    has_metadata: bool,
}

impl AuthorizedRecallSource {
    pub fn has_metadata(&self) -> bool {
        self.has_metadata
    }
    pub fn active_ids(&self) -> &[String] {
        &self.active_ids
    }
    pub fn skill_ids(&self) -> &[String] {
        &self.skill_ids
    }
    pub fn pending(&self) -> usize {
        self.pending.len()
    }
    pub fn entries(&self) -> impl Iterator<Item = &MemoryEntry> {
        self.entries.values().map(Arc::as_ref)
    }
    pub fn memory_revision(&self) -> &str {
        &self.memory_revision
    }
    pub fn enter(&self) -> crate::core_sdk::ResidentScope {
        self.lease.enter()
    }

    pub(crate) fn refresh(
        identity: Vec<u8>,
        model: &str,
        base: Option<&Self>,
        delta: crate::transport::local::RecallDelta,
    ) -> Result<Self> {
        let mut entries = base.map(|old| old.entries.clone()).unwrap_or_default();
        let mut pending = base.map(|old| old.pending.clone()).unwrap_or_default();
        let mut heat = base.map(|old| old.heat.clone()).unwrap_or_default();
        let snapshots: Vec<_> = delta
            .rows
            .into_iter()
            .map(|(row, entry)| crate::core_sdk::Snapshot::new(&row, entry))
            .collect();
        let lease = ResidentLease::publish(
            uuid::Uuid::new_v4().to_string(),
            base.map(|old| old.lease.as_ref()),
            model,
            &snapshots,
            &delta.removed,
        )?;
        for id in &delta.removed {
            entries.remove(id);
            pending.remove(id);
            heat.remove(id);
        }
        for snapshot in snapshots {
            let id = snapshot.id;
            pending.remove(&id);
            if let Some(entry) = snapshot.entry {
                if snapshot.features.is_none() {
                    pending.insert(id.clone());
                }
                heat.insert(id.clone(), snapshot.recall_count);
                entries.insert(id, Arc::new(entry));
            } else {
                entries.remove(&id);
                heat.remove(&id);
            }
        }
        let mut has_metadata = false;
        let mut skill_ids = Vec::new();
        let mut active_ids = Vec::with_capacity(entries.len());
        for entry in entries.values() {
            active_ids.push(entry.id.clone());
            if entry.kind == respire_protocol::Kind::Skill {
                skill_ids.push(entry.id.clone());
            }
            has_metadata |= entry.metadata != respire_protocol::MemoryMeta::default()
                || matches!(
                    entry.kind,
                    respire_protocol::Kind::Hypothesis
                        | respire_protocol::Kind::Reflection
                        | respire_protocol::Kind::SelfNote
                );
        }
        Ok(Self {
            identity,
            revision: delta.revision,
            memory_revision: delta.memory_revision,
            lease,
            entries,
            pending,
            heat,
            active_ids,
            skill_ids,
            has_metadata,
        })
    }
}

impl ReviewService<'_> {
    pub fn recall_source(&self) -> Result<Arc<AuthorizedRecallSource>> {
        crate::resident::authorized_source(self.store, self.owner)
    }

    /// Resolve proofs and delivery availability for this request, never from a cached verdict.
    pub fn recall_evidence(
        &self,
        source: &AuthorizedRecallSource,
        scope: &Scope,
        now: &str,
    ) -> Result<(Value, Vec<Evaluation>, Vec<Value>)> {
        respire_protocol::metadata::validate_timestamp(now)?;
        let unavailable = self
            .store
            .recall_unavailable_ids(source.memory_revision())?;
        let (checks, errors) = self.checks(source.entries(), None)?;
        let context = json!({"now":now,"request_scope":{"project":scope.project,"device":scope.device,"version":scope.version,"at":now},
            "authority_checks":checks,"unavailable_ids":unavailable});
        let evaluations = source
            .lease
            .evaluate_evidence(&self.store.retrieval_model()?, &context)?;
        Ok((context, evaluations, errors))
    }
}
