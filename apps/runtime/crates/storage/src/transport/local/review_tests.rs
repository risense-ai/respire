#![cfg(test)]

use super::*;
use crate::transport::local::StoreScope;
use respire_protocol::LocalRecord;
use rusqlite::OptionalExtension;
use serde_json::{json, Value};

fn state(store: &LocalStore) -> Result<Value> {
    let record = store.read_record("review")?.map(|record| {
        json!({
            "id": record.id, "user": record.user, "updated_at": record.updated_at,
            "deleted": record.deleted, "payload": record.payload,
        })
    });
    let mut query = store.connection.prepare(
        "SELECT json_array(seq,op_id,parent_op_id,state,hex(local_payload)) FROM sync_outbox ORDER BY seq",
    )?;
    let queue = query
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!({
        "revision": store.memory_revision()?,
        "record": record,
        "history": store.review_history("review", 20)?,
        "queue": queue,
        "witnesses": store.connection.query_row("SELECT count(*) FROM witness_log", [], |r| r.get::<_, i64>(0))?,
        "artifact": store.connection.query_row("SELECT hex(artifact) FROM core_artifacts WHERE memory_id='review'", [], |r| r.get::<_, String>(0)).optional()?,
    }))
}

fn rejected(
    store: &LocalStore,
    revision: &str,
    record: &LocalRecord,
    history: &ReviewHistoryRow,
) -> Result<()> {
    let before = state(store)?;
    assert!(store
        .commit_record_review(revision, record, history)
        .is_err());
    assert_eq!(state(store)?, before);
    Ok(())
}

#[test]
fn structured_review_validates_and_rolls_back_all_effects() -> Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path().join("review.db");
    let store = LocalStore::create_preview(&path)?;
    let canonical = root.path().canonicalize()?;
    store.install_store_scope(
        &StoreScope {
            installation: canonical.clone(),
            profile: canonical,
            database: path.canonicalize()?,
            generation: "review-test".into(),
            space: "review".into(),
            owner: "owner".into(),
        },
        Some("offline"),
    )?;
    let mut record = LocalRecord {
        id: "review".into(),
        user: "owner".into(),
        updated_at: "2026-09-01T00:00:00.000Z".into(),
        deleted: false,
        payload: serde_json::from_value(
            json!({"kind":"context","tags":"","title":"original","content":"original body",
            "user":"author","computer":"host","project":"fixture","created_at":"","updated_at":""}),
        )?,
    };
    store.put_record(&record)?;
    store.connection.execute(
        "INSERT INTO core_artifacts VALUES('review','rollback','source',x'0102')",
        [],
    )?;
    store.connection.execute(
        "INSERT INTO review_history(entry_id,record_revision,action,actor,happened_at)
        VALUES('review','historical-revision','clear_review_at','legacy actor','legacy time')",
        [],
    )?;
    record.updated_at = "2026-11-01T00:00:00.000Z".into();
    record.payload.title = "reviewed".into();
    record.payload.metadata.memory_contract = 1;
    record.payload.metadata.review_at = Some("2026-12-01T00:00:00.000Z".into());
    let review = ReviewHistoryRow {
        seq: None,
        entry_id: record.id.clone(),
        record_revision: format!("sha256:{}", "a".repeat(64)),
        action: "reschedule".into(),
        actor: json!({"kind":"owner_client","id":"owner"}).to_string(),
        happened_at: record.updated_at.clone(),
        previous_verification: None,
        next_verification: None,
        previous_review_at: None,
        next_review_at: record.payload.metadata.review_at.clone(),
        reason: None,
    };
    let revision = store.memory_revision()?;
    rejected(&store, &revision, &record, &review)?; // Metadata gate is disabled.
    store.meta_set("memory_metadata_v1_enabled", "1")?;
    rejected(&store, &"0".repeat(32), &record, &review)?;
    let mut invalid = review.clone();
    invalid.next_review_at = None;
    rejected(&store, &revision, &record, &invalid)?;
    invalid = review.clone();
    invalid.previous_review_at = Some("2026-10-01T00:00:00.000Z".into());
    rejected(&store, &revision, &record, &invalid)?;
    invalid = review.clone();
    invalid.action = "unsupported".into();
    rejected(&store, &revision, &record, &invalid)?;
    invalid.action = "revoke".into();
    invalid.reason = Some("  ".into());
    rejected(&store, &revision, &record, &invalid)?;
    invalid = review.clone();
    invalid.seq = Some(1);
    rejected(&store, &revision, &record, &invalid)?;
    invalid = review.clone();
    invalid.entry_id = "other".into();
    rejected(&store, &revision, &record, &invalid)?;
    invalid = review.clone();
    invalid.actor = json!({"kind":"owner_client","id":"other"}).to_string();
    rejected(&store, &revision, &record, &invalid)?;
    record.user = "other".into();
    rejected(&store, &revision, &record, &review)?;
    record.user = "owner".into();
    record.deleted = true;
    rejected(&store, &revision, &record, &review)?;
    record.deleted = false;
    store.connection.execute_batch(
        "CREATE TEMP TRIGGER fail_review_history BEFORE INSERT ON review_history
        BEGIN SELECT RAISE(ABORT,'simulated review history write failure'); END;",
    )?;
    rejected(&store, &revision, &record, &review)?;
    store
        .connection
        .execute_batch("DROP TRIGGER fail_review_history")?;
    let before_queue = store.sync_counts()?.0;
    store.commit_record_review(&revision, &record, &review)?;
    assert_ne!(store.memory_revision()?, revision);
    assert_eq!(store.sync_counts()?.0, before_queue + 1);
    assert_eq!(
        store.read_record("review")?.unwrap().payload.metadata,
        record.payload.metadata
    );
    assert_eq!(
        store.read_record("review")?.unwrap().payload.title,
        "reviewed"
    );
    let mut expected = review.clone();
    expected.seq = Some(2);
    assert_eq!(store.review_history("review", 1)?, vec![expected]);
    assert_eq!(store.review_history("review", 20)?.len(), 2);
    let (_, delta, _) = store.retrieval_delta(None)?;
    assert!(delta
        .iter()
        .any(|row| row.id == "review" && row.local_meta == record.payload.metadata));
    let (snapshot, entries) = store.structured_review_snapshot("owner")?;
    assert_eq!(snapshot.memory_revision, store.memory_revision()?);
    assert_eq!(entries["review"].metadata, record.payload.metadata);
    rejected(&store, &revision, &record, &review)?; // Replay uses a stale snapshot.
    record.updated_at = "2026-10-01T00:00:00.000Z".into();
    rejected(&store, &revision, &record, &review)?; // Older callers also retain their stale revision.

    let mut extra = store.read_record("review")?.unwrap();
    extra.id = "owner-deleted".into();
    extra.deleted = true;
    store.put_record(&extra)?;
    extra.id = "foreign".into();
    extra.deleted = false;
    extra.user = "other-owner".into();
    store.put_record(&extra)?;
    for id in ["review", "owner-deleted", "foreign", "absent"] {
        store.connection.execute(
            "INSERT INTO sync_remote_heads(id,rev,wire,decode_error)
             VALUES(?1,1,?2,'unavailable key')",
            [id, r#"{"user":"cloud-owner"}"#],
        )?;
    }
    let global = store.review_snapshot()?.unavailable_ids;
    assert_eq!(global, ["absent", "foreign", "owner-deleted", "review"]);
    let (snapshot, entries) = store.structured_review_snapshot("owner")?;
    assert_eq!(snapshot.unavailable_ids, ["owner-deleted", "review"]);
    assert_eq!(snapshot.memories.len(), 2);
    assert_eq!(entries.len(), 1);
    assert!(entries.contains_key("review"));
    assert_eq!(store.review_snapshot()?.unavailable_ids, global);
    Ok(())
}
