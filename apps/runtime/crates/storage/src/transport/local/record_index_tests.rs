use super::*;
use crate::memory::search::HashingEmbedder;
use crate::transport::MemoryTransport;
use respire_protocol::{LocalRecord, MemoryEntry};
use rusqlite::StatementStatus;
use serde_json::json;

struct Fixture;
impl Embedder for Fixture {
    fn model_name(&self) -> &str {
        "m3"
    }
    fn dims(&self) -> usize {
        32
    }
    fn prepare(&self, entry: &MemoryEntry) -> Result<respire_core_sdk::Prepared> {
        HashingEmbedder::new(self.dims()).prepare(entry)
    }
}

fn seed(store: &LocalStore, id: &str) -> Result<LocalRecord> {
    let entry = serde_json::from_value(json!({
        "id":id, "kind":"Context", "title":"fixture", "tags":[], "user":"author",
        "project":"", "computer":"", "importance":"normal", "parent_id":"", "emotion":0,
        "content":format!("{}first", "x".repeat(500)),
        "created_at":"2026-10-10T00:00:00Z", "updated_at":"2026-10-10T00:00:00Z"
    }))?;
    let record = LocalRecord::from_entry(&entry, "owner");
    store.put_record(&record)?;
    Ok(record)
}

fn rebuild(store: &LocalStore, repair: bool) -> Result<usize> {
    store.rebuild_local_index(
        || panic!("attempted vault access"),
        &Fixture,
        "m3",
        repair,
        |_, _| Ok(()),
    )
}

#[test]
fn tail_edit_restarts_from_a_single_indexed_change() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("index.db");
    let store = LocalStore::open(&path)?;
    store.install_structured_source()?;
    store
        .connection
        .execute_batch(LocalStore::RESIDENT_INDEX_SQL)?;
    let generation = store.active_generation_key()?;
    let mut record = seed(&store, "one")?;
    seed(&store, "two")?;
    store
        .connection
        .execute_batch("UPDATE memories SET ciphertext='legacy',nonce='evidence';")?;
    store.connection.execute(
        "INSERT INTO core_artifacts VALUES('one',?1,'legacy',X'01')",
        [&generation],
    )?;
    assert_eq!(store.light_status_counts(&generation)?.2, 0);
    assert_eq!(rebuild(&store, false)?, 2);
    assert!(!store.index_missing("m3")?);
    assert!(!store.index_pending("m3")?);
    assert_eq!(store.catalog_counts()?, (2, 2));
    assert_eq!(store.active_tree_catalog()?.links.len(), 2);
    assert_eq!(store.refresh_status_snapshot()?.indexed_count, 2);
    store.connection.execute_batch(
        "WITH RECURSIVE ids(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM ids WHERE n<100000)
         INSERT INTO retrieval_changes SELECT 'old-' || n,0 FROM ids;",
    )?;
    let before = store.retrieval_revision()?;
    let content_revision = store.memory_revision()?;
    store
        .connection
        .execute_batch("UPDATE memories SET recall_count=recall_count+1 WHERE id='one'")?;
    assert_eq!(store.memory_revision()?, content_revision);
    assert_eq!(store.retrieval_revision()?, before);
    drop(store);
    let mut store = LocalStore::reopen_partial_fixture(&path)?;
    assert_eq!(rebuild(&store, false)?, 0);
    let all = store.all(false)?;
    assert!(all.iter().all(|row| row.ciphertext.is_empty()
        && row.nonce.is_empty()
        && !row.local_artifact.is_empty()));
    record.payload.content.push_str(" tail");
    store.put_record(&record)?;
    let (range, revision) = store.pending_sql(&generation)?;
    assert_eq!(revision, before);
    let mut probe = store.connection.prepare(&format!("SELECT m.id {range}"))?;
    let ids = probe
        .query_map(params![generation, revision], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    assert_eq!(ids, ["one"]);
    assert_eq!(probe.get_status(StatementStatus::FullscanStep), 0);
    drop(probe);
    assert_eq!(store.missing_embedding()?.len(), 1);
    assert!(store.index_pending("m3")?);
    assert_eq!(store.refresh_status_snapshot()?.indexed_count, 1);
    let (revision, updated, _) = store.retrieval_delta(Some(before))?;
    assert_eq!(updated.len(), 1);
    assert!(updated[0].local_artifact.is_empty());
    use std::sync::atomic::{AtomicUsize, Ordering};
    static GENERATION_SCANS: AtomicUsize = AtomicUsize::new(0);
    GENERATION_SCANS.store(0, Ordering::Relaxed);
    store.connection.trace(Some(|sql| {
        if sql.contains("SELECT a.artifact FROM core_artifacts")
            || sql.starts_with("SELECT id FROM memories WHERE deleted=0")
            || sql.starts_with("SELECT m.id FROM memories m WHERE")
        {
            GENERATION_SCANS.fetch_add(1, Ordering::Relaxed);
        }
    }));
    assert_eq!(rebuild(&store, false)?, 1);
    assert_eq!(rebuild(&store, false)?, 0);
    store.connection.trace(None);
    assert_eq!(
        GENERATION_SCANS.load(Ordering::Relaxed),
        0,
        "one-record incremental rebuild enumerated the generation"
    );
    let (revision, updated, _) = store.retrieval_delta(Some(revision))?;
    assert_eq!(updated.len(), 1);
    assert!(!updated[0].local_artifact.is_empty());
    assert!(store.forget("one")?);
    assert_eq!(store.retrieval_delta(Some(revision))?.2, ["one"]);
    assert_eq!(store.all(false)?.len(), 1);
    assert_eq!(store.all(true)?.len(), 2);
    assert!(!store.index_missing("m3")?);
    assert!(store.connection.query_row(
        "SELECT ciphertext='legacy' AND nonce='evidence' FROM memories WHERE id='one'",
        [],
        |r| r.get::<_, bool>(0)
    )?);
    Ok(())
}

#[test]
fn concurrent_tail_edit_blocks_publication_and_retry_uses_new_body() -> Result<()> {
    for repair in [false, true] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("retry.db");
        let store = LocalStore::open(&path)?;
        store.install_structured_source()?;
        store
            .connection
            .execute_batch(LocalStore::RESIDENT_INDEX_SQL)?;
        let mut record = seed(&store, "one")?;
        let writer = LocalStore::reopen_partial_fixture(&path)?;
        let checkpoint = store.meta_get(CHECKPOINT)?;
        let mut checkpoints = 0;
        let result = store.rebuild_local_index(
            || panic!("vault"),
            &Fixture,
            "m3",
            repair,
            |_, total| {
                assert!(store.connection.is_autocommit());
                if total == 1 {
                    checkpoints += 1;
                    if checkpoints == 2 {
                        record.payload.content.push_str(" newer");
                        writer.put_record(&record)?;
                    }
                }
                Ok(())
            },
        );
        assert!(result.unwrap_err().is::<IndexSourceChanged>());
        assert_eq!(store.meta_get(CHECKPOINT)?, checkpoint);
        assert!(store.index_missing("m3")?);
        assert_eq!(rebuild(&store, false)?, 1);
        let (_, rows, _) = store.resident_delta(None, &store.active_generation_key()?)?;
        assert_eq!(rows[0].1.content, record.payload.content);
        assert!(!rows[0].0.local_artifact.is_empty());
    }
    Ok(())
}

#[test]
fn shadow_batch_refuses_stale_sources_and_checks_admission() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = LocalStore::open(&dir.path().join("candidate.db"))?;
    store.install_structured_source()?;
    store
        .connection
        .execute_batch(LocalStore::RESIDENT_INDEX_SQL)?;
    let mut record = seed(&store, "one")?;
    let target: Selection = serde_json::from_value(json!({
        "model":"candidate", "backend":"onnx", "engine":"cpu", "generation":"candidate",
        "profile":{"id":"candidate","embedding":{}},
        "backend_profile":{"id":"onnx","backend":"onnx"}
    }))?;
    store.queue_selection(&target, "task")?;
    let prepare = || {
        let rows = store.fetch_pending_candidate_batch(&target.generation, 32)?;
        assert_eq!(rows.len(), 1);
        store.prepare_record_candidates(&target, &rows, |entry| {
            assert!(store.connection.is_autocommit());
            let mut core = respire_core_sdk::Core::new()?;
            let result = core.call("prepare", json!({"model":"test-hash:32", "entry":entry}))?;
            Ok(serde_json::from_value::<respire_core_sdk::Prepared>(result)?.artifact)
        })
    };
    let stale = prepare()?;
    record.payload.content.push_str(" altered");
    store.put_record(&record)?;
    store.checkpoint_record_candidates(&target, "task", &stale)?;
    assert!(store.activate_shadow_selection(&target, "task").is_err());
    let current = prepare()?;
    assert!(store
        .checkpoint_record_candidates(&target, "other", &current)
        .is_err());
    store.checkpoint_record_candidates(&target, "task", &current)?;
    assert_eq!(store.pending_candidate_counts(&target.generation)?, (1, 1));
    assert_eq!(rebuild(&store, false)?, 1);
    record.payload.content.push_str(" again");
    store.put_record(&record)?;
    assert_eq!(store.pending_candidate_counts(&target.generation)?, (0, 1));
    assert!(store.index_missing("m3")?);
    store.checkpoint_record_candidates(&target, "task", &prepare()?)?;
    store.activate_shadow_selection(&target, "task")?;
    assert_eq!(store.retrieval_model()?, "candidate");
    Ok(())
}

#[test]
fn explicit_repair_replaces_missing_host_locator() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = LocalStore::open(&dir.path().join("repair.db"))?;
    store.install_structured_source()?;
    store
        .connection
        .execute_batch(LocalStore::RESIDENT_INDEX_SQL)?;
    seed(&store, "one")?;
    assert_eq!(rebuild(&store, true)?, 1);
    let missing = format!("rsi1:{}", "0".repeat(64));
    store.connection.execute(
        "UPDATE core_artifacts SET artifact=?1",
        [missing.as_bytes()],
    )?;
    assert!(store.index_pending("m3")?);
    assert_eq!(rebuild(&store, true)?, 1);
    assert!(!store.index_pending("m3")?);
    Ok(())
}

#[test]
fn mixed_missing_and_unready_artifacts_do_not_publish_a_complete_checkpoint() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = LocalStore::open(&dir.path().join("mixed.db"))?;
    store.install_structured_source()?;
    store
        .connection
        .execute_batch(LocalStore::RESIDENT_INDEX_SQL)?;
    seed(&store, "unready")?;
    seed(&store, "ready")?;
    assert_eq!(rebuild(&store, true)?, 2);
    let generation = store.active_generation_key()?;
    let missing = format!("rsi1:{}", "0".repeat(64));
    store.connection.execute(
        "UPDATE core_artifacts SET artifact=?1 WHERE memory_id='unready' AND model=?2",
        params![missing.as_bytes(), generation],
    )?;
    seed(&store, "missing")?;
    assert_eq!(store.pending_count(&generation)?, 1);
    assert!(store.index_pending_in_generation(&generation)?);

    assert_eq!(rebuild(&store, true)?, 2);
    assert!(
        !store.index_pending_in_generation(&generation)?,
        "rebuild reported success with an unavailable host artifact"
    );
    assert_eq!(store.active_generation_key()?, generation);
    assert_eq!(rebuild(&store, false)?, 0);
    Ok(())
}
