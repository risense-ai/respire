//! Read-only reuse of review's trusted proof resolver for recall.
use super::*;

/// Created from the local authorized read transaction, never public JSON.
pub struct AuthorizedRecallSource {
    pub(super) rows: Vec<StoredMemory>,
    pub(super) snapshots: Vec<crate::core_sdk::Snapshot>,
    pub(super) revision: String,
    pub(super) unavailable: Vec<String>,
    pub(super) target_version: Option<i64>,
    has_metadata: bool,
}

impl AuthorizedRecallSource {
    pub fn has_metadata(&self) -> bool {
        self.has_metadata
    }
    pub fn memories(&self) -> &[StoredMemory] {
        &self.rows
    }
    pub fn snapshots(&self) -> &[crate::core_sdk::Snapshot] {
        &self.snapshots
    }
    pub fn entries(&self) -> impl Iterator<Item = &MemoryEntry> {
        self.snapshots.iter().filter_map(|snapshot| snapshot.entry.as_ref())
    }
    pub fn memory_revision(&self) -> &str {
        &self.revision
    }
}

impl ReviewService<'_> {
    /// Inspect plaintext even when a stale projection claims the legacy format.
    /// No Core/model/network operation runs before detecting required semantics.
    pub fn recall_source(&self) -> Result<AuthorizedRecallSource> {
        self.project_source(false, None)
    }

    pub(super) fn project_source(&self, review: bool, target: Option<&str>) -> Result<AuthorizedRecallSource> {
        let (snapshot, bodies) = self.store.recall_snapshot(self.owner)?;
        let mut target_version = None;
        let mut bodies = bodies.into_iter();
        let mut rows = snapshot.memories;
        let mut snapshots = Vec::with_capacity(rows.len());
        let mut has_metadata = false;
        for row in &mut rows {
            if review { row.local_artifact.clear(); }
            if row.deleted {
                snapshots.push(crate::core_sdk::Snapshot::new(row, None));
                continue;
            }
            let entry = if self.store.is_plaintext() {
                let record = bodies.next().context("missing live recall body")?;
                if target == Some(&row.id) { target_version = record.version; }
                record.entry
            } else {
                let context = if review { "review snapshot" } else { "recall source" };
                MemoryEngine::open(self.keys, row).with_context(|| format!("decode {context} {}", row.id))?
            };
            ensure!(
                row.local_meta == entry.metadata,
                "invalid_metadata: recall projection differs from encrypted payload"
            );
            has_metadata |= entry.metadata != respire_protocol::MemoryMeta::default()
                || matches!(
                    entry.kind,
                    respire_protocol::Kind::Hypothesis
                        | respire_protocol::Kind::Reflection
                        | respire_protocol::Kind::SelfNote
                );
            snapshots.push(crate::core_sdk::Snapshot::new(row, Some(entry)));
        }
        Ok(AuthorizedRecallSource {
            rows,
            snapshots,
            revision: snapshot.memory_revision,
            unavailable: snapshot.unavailable_ids,
            has_metadata,
            target_version,
        })
    }

    /// The caller supplies the exact query_settings.now and actual request scope.
    /// Only this resolver can create proofs; caller JSON never supplies checks.
    pub fn recall_evidence(
        &self,
        source: &AuthorizedRecallSource,
        scope: &Scope,
        now: &str,
    ) -> Result<(Value, Vec<Evaluation>, Vec<Value>)> {
        respire_protocol::metadata::validate_timestamp(now)?;
        let (checks, errors) = self.checks(source.entries(), None)?;
        let context = json!({"now":now,"request_scope":{"project":scope.project,"device":scope.device,"version":scope.version,"at":now},
            "authority_checks":checks,"unavailable_ids":source.unavailable});
        let snapshots: Vec<_> = source.snapshots().iter().cloned().map(|mut snapshot| {
            snapshot.features = None;
            snapshot
        }).collect();
        let evaluations = crate::core_sdk::execute(
            "memory_evidence_evaluate",
            json!({
                "model":self.store.retrieval_model()?,"snapshots":snapshots,"evidence_context":context,
            }),
        )?;
        Ok((context, evaluations, errors))
    }
}
