#![cfg(test)]

use super::*;
use crate::transport::MemoryTransport;
use respire_protocol::LocalRecord;
use rusqlite::Connection;

const ID: &str = "00000000-0000-4000-8000-000000000371";
const NOW: &str = "2025-01-01T00:00:00.000Z";
const NEXT: &str = "2026-01-01T00:00:00.000Z";

fn fixture(path: &std::path::Path, converted: bool) -> Result<LocalStore> {
    let store = crate::test_store::create(path, "owner")?;
    store.meta_set("memory_metadata_v1_enabled", "1")?;
    store.put_record(&LocalRecord {
        id: ID.into(),
        user: "owner".into(),
        updated_at: NOW.into(),
        deleted: false,
        payload: serde_json::from_value(json!({
            "kind":"context", "tags":"a, b,,a ", "title":"review", "content":"body".repeat(200),
            "user":"author", "updated_at":NOW, "computer":"host", "project":"project",
            "created_at":NOW, "memory_contract":1, "summary":"summary"
        }))?,
    })?;
    if converted {
        Connection::open(path)?.execute(
            "UPDATE memories SET ciphertext='legacy', nonce='nonce', embedding_enc='vector' WHERE id=?1",
            [ID],
        )?;
    }
    Ok(store)
}

#[test]
fn keyless_review_survives_restart_and_preserves_evidence() -> Result<()> {
    for converted in [false, true] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("library.db");
        let store = fixture(&path, converted)?;
        let review = ReviewService::new(&store, "owner")?;
        let draft = review.draft_input(ID)?;
        assert_eq!(draft.claim, "body".repeat(200));
        let prepared = review.prepare(ID, &draft, NOW)?;
        assert_eq!(prepared["entry"]["content"], draft.claim);
        assert_eq!(prepared["saved"], false);
        assert_eq!(prepared["binding"]["owner"], "owner");
        let revision = draft.expected_memory_revision.unwrap();
        let saved = review.change(ID, &revision, Some(Some(NEXT.into())), None, NOW)?;
        assert_eq!(saved["review_at"], NEXT);
        assert_ne!(saved["memory_revision"], revision);
        assert!(review
            .change(ID, &revision, Some(None), None, NOW)
            .is_err_and(|err| err.to_string().contains("review_conflict")));
        drop(store);

        let store = LocalStore::open_preview(&path)?;
        let review = ReviewService::new(&store, "owner")?;
        let due = review.due(&Scope::default(), "2027-01-01T00:00:00.000Z")?;
        assert_eq!(due["due"][0]["id"], ID);
        let history = review.history(ID, 10)?;
        assert_eq!(history["history"].as_array().unwrap().len(), 1);
        assert_eq!(history["history"][0]["seq"], saved["history_seq"]);
        review.change(ID, &store.memory_revision()?, Some(None), None, NOW)?;
        let rows = store.review_history(ID, 10)?;
        assert_eq!(rows[0].action, "clear_review_at");
        assert_eq!(rows[0].previous_review_at.as_deref(), Some(NEXT));
        let record = store.read_record(ID)?.unwrap();
        assert_eq!(record.payload.metadata.review_at, None);
        assert_eq!(record.payload.content, draft.claim);
        assert_eq!(record.payload.user, "author");
        assert_eq!(record.payload.tags, "a, b,,a ");
        let row = store.all(true)?.pop().unwrap();
        assert!(row.ciphertext.is_empty() && row.nonce.is_empty() && row.embedding_enc.is_empty());
        let db = rusqlite::Connection::open(&path)?;
        let expected = if converted { ["legacy", "nonce", "vector"] } else { ["", "", ""] };
        assert!(db.prepare("SELECT 1 FROM memories WHERE ciphertext=?1 AND nonce=?2 AND embedding_enc=?3")?
            .exists(expected)?);
        assert!(store.outgoing()?.is_empty());
    }
    Ok(())
}

#[test]
fn review_denies_foreign_deleted_and_malformed_targets_and_rolls_back_history_failure() -> Result<()>
{
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("library.db");
    let store = fixture(&path, true)?;
    let review = ReviewService::new(&store, "owner")?;
    let foreign = ReviewService::new(&store, "other")?;
    assert!(foreign.draft_input(ID).is_err());
    assert!(foreign.history(ID, 10).is_err());
    let db = Connection::open(&path)?;
    db.execute_batch(
        "CREATE TRIGGER deny_history BEFORE INSERT ON review_history
        BEGIN SELECT RAISE(ABORT,'history denied'); END;",
    )?;
    let revision = store.memory_revision()?;
    let error = review
        .change(ID, &revision, Some(Some(NEXT.into())), None, NOW)
        .unwrap_err();
    assert!(error.to_string().contains("history denied"), "{error:#}");
    assert_eq!(store.memory_revision()?, revision);
    assert!(store
        .read_record(ID)?
        .unwrap()
        .payload
        .metadata
        .review_at
        .is_none());
    assert!(store.review_history(ID, 10)?.is_empty());
    assert!(store.forget_memory_exact(ID)?);
    assert!(review.draft_input(ID).is_err());
    assert!(review.recall_source()?.entries().next().is_none());
    let mut malformed = store.read_record(ID)?.unwrap();
    malformed.deleted = false;
    malformed.payload.kind = "unknown-kind".into();
    store.put_record(&malformed)?;
    assert!(review
        .recall_source()
        .is_err_and(|error| error.to_string().contains("unknown memory kind")));
    Ok(())
}
