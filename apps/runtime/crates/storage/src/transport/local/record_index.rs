//! Preview indexing. Only successful completeness checks advance the cursor.
use super::{IndexSourceChanged, LocalStore, MemorySourceChanged};
use crate::memory::search::Embedder;
use anyhow::{ensure, Result};
use respire_core_sdk::profiles::{Selection, ACTIVE_SELECTION_KEY};
use rusqlite::params;

#[cfg(test)]
#[path = "record_index_tests.rs"]
mod tests;

const CHECKPOINT: &str = "retrieval_record_checkpoint_v1";
const LIVE: &str = "FROM memories m WHERE ?2=-1 AND m.deleted=0";
const CHANGED: &str = "FROM retrieval_changes c INDEXED BY retrieval_changes_by_revision
    CROSS JOIN memories m ON m.id=c.memory_id WHERE c.revision>?2 AND m.deleted=0";

impl LocalStore {
    // The structured installer invalidates every generation on business edits.
    // A legacy artifact retained through conversion never satisfies this predicate.
    pub(super) fn artifact_match(&self) -> Result<&'static str> {
        Ok(if self.has_structured_records()? {
            "a.source GLOB 'entry-v1:*' AND length(a.source)=73 AND length(a.artifact)>0"
        } else {
            "a.source=m.ciphertext"
        })
    }

    fn missing_predicate(&self) -> Result<String> {
        Ok(format!(
            "NOT EXISTS (SELECT 1 FROM core_artifacts a WHERE a.memory_id=m.id
                    AND a.model=?1 AND {})",
            self.artifact_match()?
        ))
    }

    // A completed generation covers every unchanged ID. Reuse the resident
    // revision range for both discovery and the final transaction fence.
    fn pending_range(&self, generation: &str) -> Result<(&'static str, i64)> {
        if !self.has_structured_records()? {
            return Ok((LIVE, -1));
        }
        if let Some(value) = self.meta_get(CHECKPOINT)? {
            let (key, revision): (String, i64) = serde_json::from_str(&value)?;
            if key == generation && (0..=self.retrieval_revision()?).contains(&revision) {
                return Ok((CHANGED, revision));
            }
        }
        Ok((LIVE, -1))
    }

    pub(super) fn pending_sql(&self, generation: &str) -> Result<(String, i64)> {
        let (range, revision) = self.pending_range(generation)?;
        let missing = self.missing_predicate()?;
        Ok((format!("{range} AND {missing}"), revision))
    }

    pub(super) fn pending_count(&self, generation: &str) -> Result<i64> {
        let (sql, revision) = self.pending_sql(generation)?;
        Ok(self.connection.query_row(
            &format!("SELECT count(*) {sql}"),
            params![generation, revision],
            |row| row.get(0),
        )?)
    }

    // Publish only after checking every pending source in this writer transaction.
    pub(super) fn checkpoint_record_index(&self, generation: &str) -> Result<()> {
        let value = serde_json::to_string(&(generation, self.retrieval_revision()?))?;
        if self.meta_get(CHECKPOINT)?.as_deref() != Some(&value) {
            self.meta_set(CHECKPOINT, &value)?;
        }
        Ok(())
    }

    /// Explicit repair checks every live record. Background work checks only
    /// the changed-source range and never probes unrelated host artifacts.
    pub fn rebuild_local_index<E: Embedder>(
        &self,
        legacy_keys: impl FnOnce() -> Result<crate::memory::SessionKeys>,
        embedder: &E,
        model: &str,
        repair: bool,
        progress: impl FnMut(usize, usize) -> Result<()>,
    ) -> Result<usize> {
        if self.has_structured_records()? {
            self.build_record_index(embedder, model, true, None, repair, progress)
        } else {
            self.rebuild_index_with_progress(&legacy_keys()?, embedder, model, progress)
        }
    }

    pub(super) fn build_record_index<E: Embedder>(
        &self,
        embedder: &E,
        model: &str,
        activate: bool,
        candidate: Option<&Selection>,
        repair: bool,
        mut progress: impl FnMut(usize, usize) -> Result<()>,
    ) -> Result<usize> {
        progress(0, 0)?;
        ensure!(embedder.model_name() == model, "unexpected index model");
        let active = self.meta_get(ACTIVE_SELECTION_KEY)?;
        let generation = match candidate {
            Some(target) => respire_core_sdk::profiles::generation_key_for_profile(target)?,
            None => {
                ensure!(self.retrieval_model()? == model, "active model changed");
                self.active_generation_key()?
            }
        };
        let (range, revision) = if repair {
            (LIVE.to_owned(), -1)
        } else {
            self.pending_sql(&generation)?
        };
        let mut ids = {
            let mut query = self.connection.prepare(&format!(
                "SELECT m.id {range} ORDER BY m.dirty DESC,m.updated_at DESC"
            ))?;
            let rows =
                query.query_map(params![generation, revision], |row| row.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        if candidate.is_some() && ids.is_empty() && self.index_pending_in_generation(&generation)? {
            let mut query = self
                .connection
                .prepare("SELECT id FROM memories WHERE deleted=0")?;
            let rows = query.query_map([], |row| row.get::<_, String>(0))?;
            ids = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        }
        let total = ids.len();
        let mut completed = 0;
        for (index, id) in ids.iter().enumerate() {
            progress(index, total)?;
            let result =
                self.prepare_record_index(id, embedder, &generation, active.as_deref(), || {
                    progress(index, total)
                });
            match result {
                Ok(written) => completed += usize::from(written),
                Err(error) if error.is::<MemorySourceChanged>() => continue,
                Err(error) => return Err(error),
            }
        }
        progress(total, total)?;
        if candidate.is_none() {
            ensure!(
                self.active_generation_key()? == generation,
                "active generation changed"
            );
        }
        self.write_transaction(|| {
            ensure!(
                self.meta_get(ACTIVE_SELECTION_KEY)? == active,
                "active selection changed"
            );
            let pending = self.pending_count(&generation)?;
            if pending != 0 {
                return Err(IndexSourceChanged { pending }.into());
            }
            if activate && self.meta_get("retrieval_model")?.as_deref() != Some(model) {
                self.meta_set("retrieval_model", model)?;
            }
            if candidate.is_none() {
                self.checkpoint_record_index(&generation)?;
            }
            Ok(completed)
        })
    }

    pub(super) fn index_entry(&self, id: &str) -> Result<respire_protocol::MemoryEntry> {
        let record = self
            .read_record(id)?
            .filter(|record| !record.deleted)
            .ok_or(MemorySourceChanged)?;
        record
            .payload
            .into_entry(record.id)
            .map_err(anyhow::Error::msg)
    }

    pub(super) fn prepare_record_index<E: Embedder>(
        &self,
        id: &str,
        embedder: &E,
        generation: &str,
        active: Option<&str>,
        check: impl FnOnce() -> Result<()>,
    ) -> Result<bool> {
        let revision = self.memory_revision()?;
        let entry = self.index_entry(id)?;
        let artifact = self.record_artifact(&entry, generation)?;
        if !artifact.is_empty() && respire_core_sdk::index_ready(&[artifact])? {
            return Ok(false);
        }
        let source = super::retrieval::record_source(&entry)?;
        let prepared = embedder.prepare(&entry)?;
        ensure!(
            !prepared.artifact.is_empty(),
            "empty prepared index artifact"
        );
        check()?;
        self.write_transaction(|| {
            if revision != self.memory_revision()? || self.meta_get(ACTIVE_SELECTION_KEY)?.as_deref() != active {
                return Err(MemorySourceChanged.into());
            }
            self.connection.execute(
                "INSERT OR REPLACE INTO core_artifacts(memory_id,model,source,artifact) VALUES(?1,?2,?3,?4)",
                params![id, generation, source, prepared.artifact],
            )?;
            Ok(true)
        })
    }
}
