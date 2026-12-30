//! Resumable, source-checked local retrieval index generations.

use super::LocalStore;
use crate::transport::MemoryTransport;
use anyhow::Result;
use rusqlite::{params, OptionalExtension};
use std::borrow::Cow;

fn generation_key(model: &str) -> Result<String> { respire_core_sdk::generation_key(model) }

#[derive(Debug)]
pub struct IndexSourceChanged {
    pub pending: i64,
}

impl std::fmt::Display for IndexSourceChanged {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "index source changed during rebuild; rerun to resume ({} pending)", self.pending)
    }
}

impl std::error::Error for IndexSourceChanged {}

impl LocalStore {
    pub(super) fn index_source(&self, table: &str) -> String {
        if self.plaintext { format!("CAST({table}.local_version AS TEXT)") }
        else { format!("{table}.ciphertext") }
    }

    /// Read an exact live source and its current-generation artifact together.
    pub fn active_indexed_memory_exact(&self, id: &str, generation: &str) -> Result<Option<super::LocalRecord>> {
        use rusqlite::OptionalExtension;
        let tx = self.connection.is_autocommit().then(|| self.connection.unchecked_transaction()).transpose()?;
        let Some(mut record) = self.active_memory_exact(id)? else { return Ok(None); };
        record.memory.local_artifact = self.connection.query_row(
            "SELECT artifact FROM core_artifacts WHERE memory_id=?1 AND model=?2 AND source=?3",
            params![id, generation, record.version.to_string()], |row| row.get(0),
        ).optional()?.unwrap_or_default();
        if let Some(tx) = tx { tx.commit()?; }
        Ok(Some(record))
    }

    // Only production caller: LocalStore::all. Its SELECT reads the memories
    // primary key, so out has unique IDs. On any error all discards the entire
    // output Vec; this helper does not promise rollback for an arbitrary slice.
    pub(super) fn attach_retrieval_index(
        &self,
        out: &mut [crate::memory::model::StoredMemory],
    ) -> Result<()> {
        // Keep only the small ID lookup: collecting all joined source and
        // artifact values first would duplicate the encrypted catalog at peak.
        let positions: std::collections::HashMap<String, usize> = out
            .iter().enumerate().map(|(index, memory)| (memory.id.clone(), index)).collect();
        debug_assert_eq!(positions.len(), out.len(), "catalog IDs must be unique");
        self.visit_retrieval_index(|id, source, artifact| {
            if let Some(&index) = positions.get(id) {
                let memory = &mut out[index];
                // SQL checks the database source; also protect an earlier snapshot.
                if self.plaintext || memory.ciphertext == source {
                    memory.local_artifact = artifact.to_vec();
                }
            }
        })
    }

    pub(super) fn visit_retrieval_index(
        &self, mut visit: impl FnMut(&str, &str, &[u8]),
    ) -> Result<()> {
        let mut stmt = self.connection.prepare(
            &format!("SELECT a.memory_id,a.source,a.artifact FROM core_artifacts a
             JOIN memories m ON m.id=a.memory_id AND {}=a.source
             WHERE a.model=?1 AND m.deleted=0", self.index_source("m")),
        )?;
        let mut rows = stmt.query(params![self.active_generation_key()?])?;
        while let Some(row) = rows.next()? {
            let id = row.get_ref(0)?.as_str()?;
            let source = row.get_ref(1)?.as_str()?;
            // Validate every joined locator, even when it would not attach.
            // Use the original getter on a type failure to retain its error.
            match row.get_ref(2)? {
                rusqlite::types::ValueRef::Blob(artifact) => visit(id, source, artifact),
                _ => {
                    let artifact: Vec<u8> = row.get(2)?;
                    visit(id, source, &artifact);
                }
            }
        }
        Ok(())
    }

    pub(super) fn store_artifact(&self, memory: &crate::StoredMemory) -> Result<()> {
        // A source-only write invalidates stale locators across all generations.
        // It must not call the Core worker while holding SQLite's writer.
        let generation = if memory.deleted || memory.local_artifact.is_empty() {
            None
        } else {
            Some(generation_key(&self.retrieval_model()?)?)
        };
        let source = if self.plaintext {
            self.connection.query_row("SELECT CAST(local_version AS TEXT) FROM memories WHERE id=?1",
                [&memory.id], |row| row.get(0))?
        } else { memory.ciphertext.clone() };
        self.store_artifact_in_generation(memory, generation.as_deref(), &source)
    }

    fn store_artifact_in_generation(&self, memory: &crate::StoredMemory, generation: Option<&str>, source: &str) -> Result<()> {
        // The source guard also protects a newer artifact from an older prepared snapshot.
        self.connection.execute_batch("SAVEPOINT core_artifact_publish")?;
        let result = (|| -> Result<()> {
            self.connection.execute(
                &format!("DELETE FROM core_artifacts WHERE memory_id=?1 AND (source<>?2 OR ?3=1)
                 AND EXISTS(SELECT 1 FROM memories m WHERE m.id=?1 AND {}=?2 AND m.deleted=?3)", self.index_source("m")),
                params![memory.id, source, memory.deleted as i64],
            )?;
            if let Some(generation) = generation.filter(|_| !memory.deleted && !memory.local_artifact.is_empty()) {
                self.connection.execute(
                    &format!("INSERT OR REPLACE INTO core_artifacts(memory_id,model,source,artifact)
                     SELECT id,?2,?3,?4 FROM memories m WHERE id=?1 AND {}=?3 AND deleted=0", self.index_source("m")),
                    params![memory.id, generation, source, memory.local_artifact],
                )?;
            }
            Ok(())
        })();
        if result.is_err() {
            self.connection.execute_batch("ROLLBACK TO core_artifact_publish")?;
        }
        self.connection.execute_batch("RELEASE core_artifact_publish")?;
        result
    }

    /// Check the actual candidate snapshot before semantic retrieval, without a separate database read.
    pub fn candidates_index_ready(&self, candidates: &[crate::StoredMemory]) -> Result<bool> {
        let mut artifacts = Vec::new();
        for memory in candidates.iter().filter(|memory| !memory.deleted) {
            if memory.local_artifact.is_empty() {
                return Ok(false);
            }
            artifacts.push(memory.local_artifact.clone());
        }
        if artifacts.is_empty() {
            return Ok(true);
        }
        respire_core_sdk::index_ready(&artifacts)
    }

    /// Count current live entries and only current-generation matching artifacts.
    /// This query does not materialize ciphertext or retrieval vectors.
    pub fn light_status_counts(&self, generation: &str) -> Result<(u64, u64, u64, Option<String>)> {
        Ok(self.connection.query_row(
            &format!("SELECT count(*), count(CASE WHEN m.importance = 'trivial' THEN 1 END),
                    count(CASE WHEN EXISTS (
                        SELECT 1 FROM core_artifacts a WHERE a.memory_id=m.id
                        AND a.model=?1 AND a.source={}
                    ) THEN 1 END), max(m.updated_at)
             FROM memories m WHERE m.deleted=0", self.index_source("m")),
            [generation],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )?)
    }

    pub fn index_missing(&self, model: &str) -> Result<bool> {
        self.index_missing_in_generation(&generation_key(model)?)
    }

    pub(super) fn index_missing_in_generation(&self, generation: &str) -> Result<bool> {
        Ok(self.connection.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM memories m WHERE m.deleted=0 AND NOT EXISTS
             (SELECT 1 FROM core_artifacts r WHERE r.memory_id=m.id AND r.model=?1 AND r.source={}))", self.index_source("m")),
            params![generation], |row| row.get(0))?)
    }

    pub fn index_pending(&self, model: &str) -> Result<bool> {
        self.index_pending_by(|| generation_key(model))
    }

    fn index_pending_by<Key: AsRef<str>>(&self, resolve: impl Fn() -> Result<Key>) -> Result<bool> {
        if self.index_missing_in_generation(resolve()?.as_ref())? { return Ok(true); }
        let mut statement = self.connection.prepare(&format!("SELECT a.artifact FROM core_artifacts a JOIN memories m ON m.id=a.memory_id AND {}=a.source WHERE a.model=?1 AND m.deleted=0", self.index_source("m")))?;
        let artifacts = statement.query_map([resolve()?.as_ref()], |row| row.get::<_, Vec<u8>>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(!respire_core_sdk::index_ready(&artifacts)?)
    }

    /// Model generations are local derived data. Checkpoint each row, then activate atomically.
    /// The captured local version prevents publication for a concurrently edited source.
    /// Explicit compatibility tooling for an unchanged encrypted library.
    pub fn rebuild_legacy_index<E: crate::memory::search::Embedder>(
        &self, keys: &crate::SessionKeys, embedder: &E, model: &str,
    ) -> Result<usize> {
        anyhow::ensure!(!self.plaintext, "legacy indexing requires an encrypted library");
        let started = std::time::Instant::now();
        self.build_index(embedder, model, true, None, Some(keys), |_, _| {
            anyhow::ensure!(started.elapsed() < std::time::Duration::from_secs(15),
                "legacy index rebuild exceeded the foreground budget");
            Ok(())
        })
    }

    pub fn rebuild_index<E: crate::memory::search::Embedder>(
        &self,
        embedder: &E,
        model: &str,
    ) -> Result<usize> {
        let started = std::time::Instant::now();
        self.rebuild_index_with_progress(embedder, model, |done, total| {
            anyhow::ensure!(
                started.elapsed() < std::time::Duration::from_secs(15),
                "local index rebuild exceeded the foreground budget ({done}/{total} checked); run `rsrs reembed` to resume with progress; saved memories and keys are unchanged"
            );
            Ok(())
        })
    }

    pub fn rebuild_index_with_progress<E: crate::memory::search::Embedder>(
        &self,
        embedder: &E,
        model: &str,
        progress: impl FnMut(usize, usize) -> Result<()>,
    ) -> Result<usize> {
        self.build_index_with_progress(embedder, model, true, progress)
    }

    /// Checkpoint a candidate generation without publishing an active model.
    pub fn build_index_with_progress<E: crate::memory::search::Embedder>(
        &self, embedder: &E, model: &str,
        activate: bool, progress: impl FnMut(usize, usize) -> Result<()>,
    ) -> Result<usize> {
        self.build_index(embedder, model, activate, None, None, progress)
    }

    /// Checkpoint a single immutable model-switch candidate. This does not
    /// replace the caller's Runtime identity, sync, or activation fences.
    pub fn build_candidate_index_with_progress<E: crate::memory::search::Embedder>(
        &self, embedder: &E,
        selection: &respire_core_sdk::profiles::Selection,
        progress: impl FnMut(usize, usize) -> Result<()>,
    ) -> Result<usize> {
        respire_core_sdk::profiles::exclusive(|| {
            respire_core_sdk::profiles::scoped(selection.clone(), || {
                self.build_index(embedder, &selection.model, false, Some(selection), None, progress)
            })
        })
    }

    fn build_index<E: crate::memory::search::Embedder>(
        &self, embedder: &E, model: &str,
        activate: bool, candidate: Option<&respire_core_sdk::profiles::Selection>,
        legacy_keys: Option<&crate::SessionKeys>,
        mut progress: impl FnMut(usize, usize) -> Result<()>,
    ) -> Result<usize> {
        anyhow::ensure!(self.plaintext || legacy_keys.is_some(),
            "legacy library requires explicit compatibility indexing with original keys");
        progress(0, 0)?;
        if let Some(selection) = candidate {
            anyhow::ensure!(embedder.model_name() == selection.model, "candidate embedder does not match the immutable target");
        }
        let pinned = candidate.map(respire_core_sdk::profiles::generation_key_for_profile).transpose()?;
        let resolve = || -> Result<Cow<'_, str>> {
            match pinned.as_deref() {
                Some(generation) => Ok(Cow::Borrowed(generation)),
                // Legacy settings can be reread between progress checkpoints.
                None => generation_key(model).map(Cow::Owned),
            }
        };
        let missing = self.index_missing_in_generation(resolve()?.as_ref())?;
        if !missing && self.meta_get("retrieval_model")?.as_deref() == Some(model)
            && !self.index_pending_by(resolve)?
        {
            progress(0, 0)?;
            return Ok(0);
        }
        progress(0, 0)?;
        let select = if self.plaintext { super::entries::record_select() }
            else { format!("{} m", super::catalog::MEMORY_SELECT) };
        let sql = if missing { format!("{select} WHERE deleted=0 AND NOT EXISTS
            (SELECT 1 FROM core_artifacts r WHERE r.memory_id=m.id AND r.model=?1 AND r.source={})
            ORDER BY dirty DESC,updated_at DESC", self.index_source("m")) }
            else { format!("{select} WHERE deleted=0") };
        let mut statement = self.connection.prepare(&sql)?;
        let generation = resolve()?;
        let parameters = rusqlite::params_from_iter(missing.then_some(generation.as_ref()));
        let candidates = if self.plaintext {
            statement.query_map(parameters, super::entries::read_record)?
                .map(|row| row.map(|record| (record.memory, Some(record.entry), Some(record.version.to_string()))))
                .collect::<rusqlite::Result<Vec<_>>>()?
        } else {
            statement.query_map(parameters, |row| Self::row_to_memory(row, self.plaintext))?.map(|row| {
                let memory = row?;
                Ok((memory, None, None))
            }).collect::<Result<Vec<_>>>()?
        };
        progress(0, candidates.len())?;
        let mut completed = 0;
        for (index, (stored, captured, source)) in candidates.iter().enumerate() {
            let source = source.as_deref().unwrap_or(&stored.ciphertext);
            progress(index, candidates.len())?;
            let generation = resolve()?;
            // Reuse only the statement; observe artifacts after every progress
            // checkpoint so resumed/published rows and errors keep their order.
            let artifact = self.connection.prepare_cached(
                "SELECT artifact FROM core_artifacts WHERE memory_id=?1 AND model=?2 AND source=?3",
            )?.query_row(
                params![stored.id, generation.as_ref(), source], |r| r.get::<_, Vec<u8>>(0),
            ).optional()?;
            if let Some(artifact) = artifact {
                if respire_core_sdk::index_ready(&[artifact])? { continue; }
            }
            let entry = match captured {
                Some(entry) => Cow::Borrowed(entry),
                None => Cow::Owned(crate::MemoryEngine::open(legacy_keys.ok_or_else(|| anyhow::anyhow!("original legacy keys required"))?, stored)?),
            };
            let t_prep = std::time::Instant::now();
            let prepared = embedder.prepare(&entry)?;
            let prep_ms = t_prep.elapsed().as_millis();
            if std::env::var("RSRS_REBUILD_TRACE").as_deref() == Ok("1") {
                eprintln!("[rebuild] {}/{} chars={} art={}B prepare={}ms", index + 1, candidates.len(), entry.content.chars().count(), prepared.artifact.len(), prep_ms);
            }
            progress(index, candidates.len())?;
            let mut derived = stored.clone();
            derived.local_artifact = prepared.artifact;
            self.store_artifact_in_generation(&derived, Some(resolve()?.as_ref()), source)?;
            completed += 1;
        }
        progress(candidates.len(), candidates.len())?;
        let tx = rusqlite::Transaction::new_unchecked(&self.connection, rusqlite::TransactionBehavior::Immediate)?;
        let missing: i64 = tx.query_row(
            &format!("SELECT COUNT(*) FROM memories m WHERE deleted=0 AND NOT EXISTS
             (SELECT 1 FROM core_artifacts r WHERE r.memory_id=m.id AND r.model=?1 AND r.source={})", self.index_source("m")),
            params![resolve()?.as_ref()], |r| r.get(0))?;
        if missing != 0 {
            return Err(IndexSourceChanged { pending: missing }.into());
        }
        if activate {
            tx.execute("INSERT OR REPLACE INTO meta(key,value) VALUES('retrieval_model',?1)", params![model])?;
        }
        tx.commit()?;
        Ok(completed)
    }

    pub fn retrieval_model(&self) -> Result<String> {
        let selection = self.active_selection()?;
        Ok(selection.map(|s| s.model).unwrap_or_else(|| "m3".to_owned()))
    }

    pub fn active_selection(&self) -> Result<Option<respire_core_sdk::profiles::Selection>> {
        self.meta_get(respire_core_sdk::profiles::ACTIVE_SELECTION_KEY)?.map(|v| serde_json::from_str(&v).map_err(Into::into)).transpose()
    }

    /// Clear only this task's pending markers; a late failure cannot erase a newer task.
    /// None is reserved for startup under exclusive library ownership.
    pub fn clear_pending_selection(&self, task_id: Option<&str>) -> Result<()> {
        let tx = rusqlite::Transaction::new_unchecked(&self.connection, rusqlite::TransactionBehavior::Immediate)?;
        let matches: bool = tx.query_row(
            "SELECT ?1 IS NULL OR EXISTS(SELECT 1 FROM meta WHERE key='embedding_pending_task_v1'
             AND json_extract(value,'$.id')=?1)", [task_id], |row| row.get(0),
        )?;
        if matches {
            tx.execute("DELETE FROM meta WHERE key IN ('embedding_pending_selection_v1','embedding_pending_task_v1')", [])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn pending_selection(&self) -> Result<Option<respire_core_sdk::profiles::Selection>> {
        self.meta_get("embedding_pending_selection_v1")?
            .map(|value| serde_json::from_str(&value).map_err(Into::into))
            .transpose()
    }

    pub fn active_generation_key(&self) -> Result<String> {
        match self.active_selection()? {
            Some(selection) => respire_core_sdk::profiles::generation_key_for_profile(&selection),
            None => respire_core_sdk::execute("index_generation",serde_json::json!({"model":"m3","config":respire_core_sdk::legacy_effective_model_config()?})),
        }
    }

    pub fn queue_selection(&self, selection: &respire_core_sdk::profiles::Selection, task_id: &str) -> Result<()> {
        let tx = rusqlite::Transaction::new_unchecked(&self.connection,rusqlite::TransactionBehavior::Immediate)?;
        tx.execute("INSERT OR REPLACE INTO meta(key,value) VALUES('embedding_pending_selection_v1',?1)",[serde_json::to_string(selection)?])?;
        tx.execute("INSERT OR REPLACE INTO meta(key,value) VALUES('embedding_pending_task_v1',?1)",[serde_json::to_string(&serde_json::json!({"id":task_id,"phase":"queued"}))?])?;
        tx.commit()?;
        Ok(())
    }

    /// Only the library transaction publishes the complete immutable selection.
    pub fn activate_selection(&self, selection: &respire_core_sdk::profiles::Selection, source_revision: &str) -> Result<()> {
        anyhow::ensure!(!selection.generation.is_empty(), "candidate generation is missing");
        let tx = rusqlite::Transaction::new_unchecked(&self.connection, rusqlite::TransactionBehavior::Immediate)?;
        let revision: String = tx.query_row("SELECT value FROM meta WHERE key='memory_revision_v1'", [], |r| r.get(0))?;
        anyhow::ensure!(revision == source_revision, "library sources changed before model activation; resume the switch");
        let missing: i64 = tx.query_row(&format!("SELECT COUNT(*) FROM memories m WHERE deleted=0 AND NOT EXISTS (SELECT 1 FROM core_artifacts a WHERE a.memory_id=m.id AND a.model=?1 AND a.source={})", self.index_source("m")),[&selection.generation],|row|row.get(0))?;
        anyhow::ensure!(missing == 0,"candidate main index is incomplete");
        write_active_selection(&tx, selection, &serde_json::to_string(selection)?)?;
        tx.commit()?;
        Ok(())
    }
}

pub(super) fn write_active_selection(
    tx: &rusqlite::Transaction<'_>,
    selection: &respire_core_sdk::profiles::Selection,
    wire: &str,
) -> Result<()> {
    tx.execute("INSERT OR REPLACE INTO meta(key,value) VALUES(?1,?2)", [respire_core_sdk::profiles::ACTIVE_SELECTION_KEY, wire])?;
    tx.execute("INSERT OR REPLACE INTO meta(key,value) VALUES('retrieval_model',?1)", [&selection.model])?;
    tx.execute("DELETE FROM meta WHERE key IN ('embedding_pending_selection_v1','embedding_pending_task_v1')", [])?;
    Ok(())
}

#[cfg(test)]
mod copy_tests {
    use super::*;

    #[test]
    fn light_status_counts_pick_only_live_current_artifacts_and_diaries() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = LocalStore::open(&dir.path().join("status.db"))?;
        assert_eq!(store.light_status_counts("current")?, (0, 0, 0, None));
        store.connection.execute_batch(
            "INSERT INTO memories(id,ciphertext,updated_at,importance,deleted) VALUES
              ('memory','m','2026-11-24T02:00:00Z','normal',0),
              ('diary','d','2026-11-24T01:00:00Z','trivial',0),
              ('stale','new','2026-11-24T03:00:00Z','normal',0),
              ('deleted','gone','2026-11-24T04:00:00Z','trivial',1);
             INSERT INTO core_artifacts(memory_id,model,source,artifact) VALUES
              ('memory','current','m',X'01'),('diary','other','d',X'02'),
              ('stale','current','old',X'03'),('deleted','current','gone',X'04');",
        )?;
        assert_eq!(
            store.light_status_counts("current")?,
            (3, 1, 1, Some("2026-11-24T03:00:00Z".to_owned())),
        );
        Ok(())
    }

    #[test]
    fn attachments_preserve_source_deleted_model_and_subset_guards() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = LocalStore::open(&dir.path().join("attach.db"))?;
        let mut one = super::super::tests::sample("one");
        one.local_artifact = vec![1, 2, 3];
        let mut two = super::super::tests::sample("two");
        two.local_artifact = vec![4, 5, 6];
        store.put(&one)?;
        store.put(&two)?;
        // IDs, not ciphertext/artifact identity, distinguish rows.
        let mut duplicate = one.clone();
        duplicate.id = "duplicate".into();
        store.put(&duplicate)?;
        let mut missing = one.clone();
        missing.id = "missing".into();
        missing.local_artifact.clear();
        store.put(&missing)?;
        let all = store.all(false)?;
        assert_eq!(all.iter().map(|memory| &memory.id).collect::<std::collections::HashSet<_>>().len(), all.len());
        let mut actual = all.clone();
        let mut expected = all.clone();
        for memory in actual.iter_mut().chain(expected.iter_mut()) { memory.local_artifact.clear(); }
        let mut statement = store.connection.prepare("SELECT a.memory_id,a.source,a.artifact FROM core_artifacts a JOIN memories m ON m.id=a.memory_id AND m.ciphertext=a.source WHERE a.model=?1 AND m.deleted=0")?;
        let artifacts = statement.query_map([generation_key("m3")?], |row| {
            Ok(((row.get::<_, String>(0)?, row.get::<_, String>(1)?), row.get::<_, Vec<u8>>(2)?))
        })?.collect::<rusqlite::Result<std::collections::HashMap<_, _>>>()?;
        for memory in &mut expected {
            if let Some(artifact) = artifacts.get(&(memory.id.clone(), memory.ciphertext.clone())) {
                memory.local_artifact = artifact.clone();
            }
        }
        store.attach_retrieval_index(&mut actual)?;
        // Debug covers local-only fields skipped by wire serde, plus ordering.
        assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
        drop(statement);
        assert_eq!(all.len(), 4);
        assert_eq!(all.iter().find(|m| m.id == "duplicate").ok_or_else(|| anyhow::anyhow!("duplicate fixture missing"))?.local_artifact, one.local_artifact);
        assert!(all.iter().find(|m| m.id == "missing").ok_or_else(|| anyhow::anyhow!("missing fixture absent"))?.local_artifact.is_empty());
        let mut stale = one.clone();
        stale.ciphertext = "older source".into();
        stale.local_artifact.clear();
        store.attach_retrieval_index(std::slice::from_mut(&mut stale))?;
        assert!(stale.local_artifact.is_empty());
        let mut subset = vec![two.clone()];
        subset[0].local_artifact.clear();
        store.attach_retrieval_index(&mut subset)?;
        assert_eq!(subset[0].local_artifact, two.local_artifact);
        store.connection.execute("UPDATE core_artifacts SET model='other-generation' WHERE memory_id='one'", [])?;
        store.connection.execute("UPDATE memories SET deleted=1 WHERE id='two'", [])?;
        let all = store.all(true)?;
        assert_eq!(all.len(), 4);
        assert!(all.iter().filter(|m| m.id != "duplicate").all(|m| m.local_artifact.is_empty()));
        store.attach_retrieval_index(&mut [])?;
        store.connection.execute("UPDATE core_artifacts SET artifact='not-a-blob' WHERE memory_id='duplicate'", [])?;
        assert!(store.attach_retrieval_index(std::slice::from_mut(&mut stale)).is_err());
        assert!(store.all(false).is_err());
        store.connection.execute("DROP TABLE core_artifacts", [])?;
        assert!(store.attach_retrieval_index(&mut subset).is_err());
        Ok(())
    }
}

#[cfg(test)]
#[path = "retrieval_generation_tests.rs"]
mod generation_tests;
