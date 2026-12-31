//! Resumable, source-checked local retrieval index generations.

use super::LocalStore;
#[cfg(test)]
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
    pub(super) fn index_source(&self) -> &'static str {
        if self.plaintext { "'v:' || m.local_version" } else { "m.ciphertext" }
    }

    pub(super) fn artifact_insert(&self) -> String {
        format!("INSERT OR REPLACE INTO core_artifacts(memory_id,model,source,artifact)
            SELECT id,?2,{0},?4 FROM memories m WHERE id=?1 AND {0}=?3 AND deleted=0", self.index_source())
    }

    /// Read diary eligibility and version in one scan without loading plaintext bodies.
    pub fn diary_index_entries(&self) -> Result<Vec<(crate::StoredMemory, Option<String>)>> {
        let token = if self.plaintext { self.index_source() } else { "NULL" };
        let columns = super::catalog::MEMORY_COLUMNS;
        let mut statement = self.connection.prepare(&format!(
            "SELECT {columns}, {token} AS diary_version FROM memories m
             WHERE deleted=0 AND importance='trivial' ORDER BY created_at DESC, id"))?;
        let rows = statement.query_map([], |row| Ok((Self::row_to_memory(row)?, row.get("diary_version")?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Keep trivial eligibility, version tokens and full bodies in one read snapshot.
    pub fn diary_search_entries(&self) -> Result<(Vec<(crate::StoredMemory, Option<String>)>, Vec<super::LocalEntry>)> {
        let tx = self.connection.unchecked_transaction()?;
        let sources = self.diary_index_entries()?;
        let bodies = self.live_bodies(sources.iter().map(|(row, _)| row))?;
        tx.commit()?;
        Ok((sources, bodies))
    }

    pub fn diary_index_source(&self, id: &str) -> Result<Option<String>> {
        if !self.plaintext { return Ok(None); }
        let sql = format!("SELECT {} FROM memories m WHERE id=?1 AND deleted=0 AND importance='trivial'", self.index_source());
        Ok(Some(self.connection.prepare_cached(&sql)?.query_row([id], |row| row.get(0))?))
    }

    /// Capture the plaintext version with its body. Legacy rows already carry their ciphertext source.
    pub fn index_input(&self, row: &crate::StoredMemory,
        decrypt: impl FnOnce(&crate::StoredMemory) -> Result<crate::MemoryEntry>,
    ) -> Result<(crate::MemoryEntry, Option<String>)> {
        if !self.plaintext { return Ok((decrypt(row)?, None)); }
        // A diary may be promoted or deleted after enumeration. Qualify the body and token together.
        let diary = if row.local_importance == "trivial" { " AND deleted=0 AND importance='trivial'" } else { "" };
        let sql = format!("SELECT {},extras,{} FROM memories m WHERE id=?1{diary}",
            super::catalog::entry_json("m"), self.index_source());
        let mut statement = self.connection.prepare_cached(&sql)?;
        let mut rows = statement.query([&row.id])?;
        let current = rows.next()?.ok_or(super::MemorySourceChanged)?;
        let entry = super::entries::decode_entry(current.get_ref(0)?.as_str()?, current.get_ref(1)?.as_str()?)?;
        Ok((entry, Some(current.get(2)?)))
    }

    /// Read an exact live source and its current-generation artifact together.
    pub fn active_indexed_memory_exact(&self, id: &str, generation: &str) -> Result<Option<crate::StoredMemory>> {
        let snapshot = self.connection.is_autocommit().then(|| self.connection.unchecked_transaction()).transpose()?;
        let Some(mut memory) = self.active_memory_exact(id)? else { return Ok(None); };
        memory.local_artifact = self.current_artifact(id, generation)?.unwrap_or_default();
        if let Some(snapshot) = snapshot { snapshot.commit()?; }
        Ok(Some(memory))
    }

    fn current_artifact(&self, id: &str, generation: &str) -> Result<Option<Vec<u8>>> {
        Ok(self.connection.prepare_cached(&format!(
            "SELECT a.artifact FROM core_artifacts a JOIN memories m ON m.id=a.memory_id
             WHERE m.id=?1 AND a.model=?2 AND a.source={} AND m.deleted=0", self.index_source()))?
            .query_row(params![id, generation], |row| row.get(0)).optional()?)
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
        let mut stmt = self.connection.prepare(&format!(
            "SELECT a.memory_id,a.source,a.artifact FROM core_artifacts a
             JOIN memories m ON m.id=a.memory_id AND {}=a.source
             WHERE a.model=?1 AND m.deleted=0", self.index_source()
        ))?;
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
        // The enclosing row savepoint owns the new version and its prepared artifact.
        self.connection.execute(&format!("DELETE FROM core_artifacts WHERE memory_id=?1 AND
            (?2 OR source<>(SELECT {} FROM memories m WHERE m.id=?1))", self.index_source()),
            params![memory.id, memory.deleted])?;
        if !memory.deleted && !memory.local_artifact.is_empty() {
            let source: String = self.connection.query_row(&format!("SELECT {} FROM memories m WHERE id=?1",
                self.index_source()), [&memory.id], |row| row.get(0))?;
            anyhow::ensure!(self.set_artifact(&memory.id, &memory.local_artifact, &source)?, super::MemorySourceChanged);
        }
        Ok(())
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
        Ok(self.connection.query_row(&format!(
            "SELECT count(*), count(CASE WHEN m.importance = 'trivial' THEN 1 END),
                    count(CASE WHEN EXISTS (
                        SELECT 1 FROM core_artifacts a WHERE a.memory_id=m.id
                        AND a.model=?1 AND a.source={}
                    ) THEN 1 END), max(m.updated_at)
             FROM memories m WHERE m.deleted=0", self.index_source()),
            [generation],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )?)
    }

    pub fn index_missing(&self, model: &str) -> Result<bool> {
        self.index_missing_in_generation(&generation_key(model)?)
    }

    pub(super) fn missing_index_filter(&self) -> String {
        format!("m.deleted=0 AND NOT EXISTS (SELECT 1 FROM core_artifacts a
            WHERE a.memory_id=m.id AND a.model=?1 AND a.source={})", self.index_source())
    }

    pub(super) fn index_missing_in_generation(&self, generation: &str) -> Result<bool> {
        Ok(self.connection.query_row(&format!("SELECT EXISTS(SELECT 1 FROM memories m WHERE {})",
            self.missing_index_filter()), [generation], |row| row.get(0))?)
    }

    pub fn index_pending(&self, model: &str) -> Result<bool> {
        self.index_pending_by(|| generation_key(model))
    }

    fn index_pending_by<Key: AsRef<str>>(&self, resolve: impl Fn() -> Result<Key>) -> Result<bool> {
        if self.index_missing_in_generation(resolve()?.as_ref())? { return Ok(true); }
        let mut statement = self.connection.prepare(&format!("SELECT a.artifact FROM core_artifacts a JOIN memories m ON m.id=a.memory_id AND {}=a.source WHERE a.model=?1 AND m.deleted=0", self.index_source()))?;
        let artifacts = statement.query_map([resolve()?.as_ref()], |row| row.get::<_, Vec<u8>>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(!respire_core_sdk::index_ready(&artifacts)?)
    }

    /// Model generations are local derived data. Checkpoint each row, then activate atomically.
    /// A source check prevents a concurrent edit from publishing stale index locators.
    pub fn rebuild_index<E: crate::memory::search::Embedder>(
        &self,
        keys: &crate::memory::SessionKeys,
        embedder: &E,
        model: &str,
    ) -> Result<usize> {
        let started = std::time::Instant::now();
        self.rebuild_index_with_progress(keys, embedder, model, |done, total| {
            anyhow::ensure!(
                started.elapsed() < std::time::Duration::from_secs(15),
                "local index rebuild exceeded the foreground budget ({done}/{total} checked); run `rsrs reembed` to resume with progress; saved memories and keys are unchanged"
            );
            Ok(())
        })
    }

    pub fn rebuild_index_with_progress<E: crate::memory::search::Embedder>(
        &self,
        keys: &crate::memory::SessionKeys,
        embedder: &E,
        model: &str,
        progress: impl FnMut(usize, usize) -> Result<()>,
    ) -> Result<usize> {
        self.build_index_with_progress(keys, embedder, model, true, progress)
    }

    /// Checkpoint a candidate generation without publishing an active model.
    pub fn build_index_with_progress<E: crate::memory::search::Embedder>(
        &self, keys: &crate::memory::SessionKeys, embedder: &E, model: &str,
        activate: bool, progress: impl FnMut(usize, usize) -> Result<()>,
    ) -> Result<usize> {
        self.build_index(Some(keys), embedder, model, activate, None, false, progress)
    }

    /// Checkpoint a single immutable model-switch candidate. This does not
    /// replace the caller's Runtime identity, sync, or activation fences.
    pub fn build_candidate_index_with_progress<E: crate::memory::search::Embedder>(
        &self, keys: &crate::memory::SessionKeys, embedder: &E,
        selection: &respire_core_sdk::profiles::Selection,
        progress: impl FnMut(usize, usize) -> Result<()>,
    ) -> Result<usize> {
        respire_core_sdk::profiles::exclusive(|| {
            respire_core_sdk::profiles::scoped(selection.clone(), || {
                self.build_index(Some(keys), embedder, &selection.model, false, Some(selection), false, progress)
            })
        })
    }

    /// Rebuild every live source on a detached converted copy, even if old locators look current.
    pub fn rebuild_plaintext_index_with_progress<E: crate::memory::search::Embedder>(
        &self, embedder: &E, progress: impl FnMut(usize, usize) -> Result<()>,
    ) -> Result<usize> {
        anyhow::ensure!(self.plaintext, "expected a converted library");
        let selection = self.active_selection()?;
        let model = selection.as_ref().map_or("m3", |s| s.model.as_str());
        respire_core_sdk::profiles::scoped(selection.clone(), || {
            let count = self.build_index(None, embedder, model, false, selection.as_ref(), true, progress)?;
            anyhow::ensure!(!self.index_pending_by(|| self.active_generation_key())?, "converted index is incomplete");
            Ok(count)
        })
    }

    fn build_index<E: crate::memory::search::Embedder>(
        &self, keys: Option<&crate::memory::SessionKeys>, embedder: &E, model: &str,
        activate: bool, candidate: Option<&respire_core_sdk::profiles::Selection>,
        force: bool, mut progress: impl FnMut(usize, usize) -> Result<()>,
    ) -> Result<usize> {
        progress(0, 0)?;
        if force || candidate.is_some() {
            anyhow::ensure!(embedder.model_name() == model, "candidate embedder does not match the immutable target");
        }
        let pinned = candidate.map(respire_core_sdk::profiles::generation_key_for_profile).transpose()?;
        let resolve = || -> Result<Cow<'_, str>> {
            match pinned.as_deref() {
                Some(generation) => Ok(Cow::Borrowed(generation)),
                // Legacy settings can be reread between progress checkpoints.
                None => generation_key(model).map(Cow::Owned),
            }
        };
        let missing = !force && self.index_missing_in_generation(resolve()?.as_ref())?;
        if !force && !missing && self.meta_get("retrieval_model")?.as_deref() == Some(model)
            && !self.index_pending_by(resolve)?
        {
            progress(0, 0)?;
            return Ok(0);
        }
        progress(0, 0)?;
        let candidates = if missing {
            self.fetch_pending_candidate_batch(resolve()?.as_ref(), i64::MAX as usize)?
        } else {
            let mut statement = self.catalog_statement(false)?;
            let rows = statement.query_map([], Self::row_to_memory)?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        progress(0, candidates.len())?;
        let mut completed = 0;
        for (index, stored) in candidates.iter().enumerate() {
            progress(index, candidates.len())?;
            let generation = resolve()?;
            let artifact = if force { None } else { self.current_artifact(&stored.id, &generation)? };
            if let Some(artifact) = artifact {
                if respire_core_sdk::index_ready(&[artifact])? { continue; }
            }
            let t_open = std::time::Instant::now();
            let (entry, source) = self.index_input(stored, |row| crate::MemoryEngine::open(
                keys.ok_or_else(|| anyhow::anyhow!("missing legacy keys"))?, row))?;
            let open_ms = t_open.elapsed().as_millis();
            let t_prep = std::time::Instant::now();
            let prepared = embedder.prepare(&entry)?;
            let prep_ms = t_prep.elapsed().as_millis();
            if std::env::var("RSRS_REBUILD_TRACE").as_deref() == Ok("1") {
                eprintln!("[rebuild] {}/{} chars={} art={}B open={}ms prepare={}ms", index + 1, candidates.len(), entry.content.chars().count(), prepared.artifact.len(), open_ms, prep_ms);
            }
            progress(index, candidates.len())?;
            anyhow::ensure!(!prepared.artifact.is_empty(), "index preparation returned an empty artifact");
            let written = self.connection.execute(&self.artifact_insert(),
                params![stored.id, generation.as_ref(), source.as_deref().unwrap_or(&stored.ciphertext), prepared.artifact])?;
            anyhow::ensure!(written == 1, IndexSourceChanged { pending: 1 });
            completed += 1;
        }
        progress(candidates.len(), candidates.len())?;
        let tx = rusqlite::Transaction::new_unchecked(&self.connection, rusqlite::TransactionBehavior::Immediate)?;
        let missing: i64 = tx.query_row(&format!("SELECT COUNT(*) FROM memories m WHERE {}",
            self.missing_index_filter()), [resolve()?.as_ref()], |r| r.get(0))?;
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
        anyhow::ensure!(!self.index_missing_in_generation(&selection.generation)?, "candidate main index is incomplete");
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
