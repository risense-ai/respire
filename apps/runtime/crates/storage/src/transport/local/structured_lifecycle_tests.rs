#![cfg(test)]

use super::*;
use crate::transport::local::{MemorySourceChanged, ReviewHistoryRow};
use serde_json::json;

const OLD: &str = "2020-01-01T00:00:00.000Z";

fn fixture(path: &std::path::Path) -> Result<LocalStore> {
    let store = LocalStore::open(path)?;
    assert!(!store.has_structured_records()?);
    assert!(store.read_record("missing").is_err());
    store.install_structured_source()?;
    store.meta_set("memory_metadata_v1_enabled", "1")?;
    Ok(store)
}

fn seed(store: &LocalStore, id: &str, legacy: bool) -> Result<LocalRecord> {
    let record = LocalRecord {
        id: id.into(),
        user: "owner".into(),
        updated_at: OLD.into(),
        deleted: false,
        payload: serde_json::from_value(json!({
            "kind":"context","tags":"tag","title":"diary","content":"body".repeat(200),
            "user":"author","updated_at":OLD,"computer":"host","project":"proj",
            "created_at":OLD,"parent_id":"root","importance":"trivial","device":"device",
            "modified_by":"editor","emotion":0.25,"supersedes":"before","superseded_by":"after",
            "see_also":["linked"],"future":{"nested":true},"memory_contract":1,"summary":"summary"
        }))?,
    };
    if legacy {
        store.connection.execute(
            "INSERT INTO memories(id,dirty,ciphertext,nonce,embedding_enc)
            VALUES(?1,0,'legacy','nonce','vector')",
            [id],
        )?;
        structured_record::write(&store.connection, &record, None)?;
    } else {
        store.put_record_checked(&record, &store.memory_revision()?)?;
    }
    Ok(record)
}

fn derivatives(store: &LocalStore, id: &str) -> Result<()> {
    for sql in [
        "UPDATE memories SET embedding=x'01', recall_count=2 WHERE id=?1",
        "INSERT INTO core_artifacts VALUES(?1,'model','source',x'01')",
        "INSERT INTO memory_chunks VALUES(?1,0,x'01')",
        "INSERT INTO retrieval_generations VALUES(?1,'model','source',x'01',x'02')",
    ] {
        store.connection.execute(sql, [id])?;
    }
    Ok(())
}

fn cleared(store: &LocalStore, id: &str) -> Result<()> {
    assert!(store.read_record(id)?.is_none());
    assert!(store.connection.query_row(
        "SELECT user='owner' AND deleted=1 AND dirty=0
        AND content IS NULL AND payload_user IS NULL AND payload_updated_at IS NULL
        AND ciphertext='' AND nonce='' AND embedding_enc='' AND embedding IS NULL AND recall_count=0
        AND title='' AND kind='' AND content_head='' AND tags='' AND project='' AND computer=''
        AND parent_id='' AND created_at='' AND importance='' AND device='' AND modified_by=''
        AND emotion=-1 AND supersedes='' AND superseded_by='' AND see_also='[]' AND extensions='{}'
        AND memory_contract=0 AND summary IS NULL AND source_refs='[]' AND review_at IS NULL
        AND valid_until IS NULL AND artifact IS NULL AND verification IS NULL
        AND NOT EXISTS(SELECT 1 FROM core_artifacts WHERE memory_id=?1)
        AND NOT EXISTS(SELECT 1 FROM retrieval_generations WHERE memory_id=?1)
        AND NOT EXISTS(SELECT 1 FROM memory_chunks WHERE memory_id=?1)
        AND NOT EXISTS(SELECT 1 FROM memory_entries WHERE id=?1)
        AND (SELECT count(*) FROM witness_log WHERE entry_id=?1 AND action='purge')=1
        FROM memories WHERE id=?1",
        [id],
        |r| r.get::<_, bool>(0)
    )?);
    assert!(store.witness_verify()?.intact);
    assert!(store.outgoing()?.is_empty());
    Ok(())
}

#[test]
fn purge_receipts_after_restart() -> Result<()> {
    for legacy in [false, true] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("library.db");
        let store = fixture(&path)?;
        store.meta_set("unrelated", "not JSON")?;
        if !legacy {
            store.install_memory_receipt_index()?;
        }
        let mut expected = Vec::new();
        for id in ["manual", "remote", "due", "recent", "active"] {
            let mut row = seed(&store, id, legacy)?;
            row.deleted = id != "active";
            if id == "recent" {
                row.updated_at = chrono::Utc::now().to_rfc3339();
            }
            store.put_record(&row)?;
            for shape in ["snapshot", "item", "both"] {
                let op = format!("{id}-{shape}");
                let key = format!("v1_memory_receipt_{op}");
                let mut receipt = json!({
                    "operation_id":op, "memory_id":id, "fingerprint":"a".repeat(64),
                    "outcome":"committed", "committed_at":OLD, "record_revision":null,
                    "idempotency_key":op
                });
                let mut redacted = receipt.clone();
                redacted["purged"] = json!(true);
                if shape != "snapshot" {
                    receipt["item"] = json!({"id":id,"content":"private"});
                }
                if shape != "item" {
                    receipt["snapshot"] = json!({"id":id,"ciphertext":"legacy"});
                    receipt["parent_id"] = json!("parent");
                }
                store.meta_set(&key, &receipt.to_string())?;
                let keep = matches!(id, "recent" | "active");
                expected.push((key, if keep { receipt } else { redacted }));
            }
        }
        if legacy {
            store.install_memory_receipt_index()?;
        }
        assert!(store.purge_memory_exact("manual")?);
        assert!(store.purge_memory_exact("manual")?);
        store.purge_content("remote")?;
        assert_eq!(store.auto_purge_old(30)?, 1);
        drop(store);
        let store = LocalStore::reopen_partial_fixture(&path)?;
        let plan: String = store.connection.query_row(
            &format!("EXPLAIN QUERY PLAN {PURGE_RECEIPTS}"),
            ["manual"],
            |row| row.get(3),
        )?;
        assert!(
            plan.contains("SEARCH meta USING INDEX memory_receipt_by_id"),
            "{plan}"
        );
        for (key, value) in expected {
            let raw = store.meta_get(&key)?.unwrap();
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&raw)?,
                value,
                "{key}"
            );
        }
        for id in ["manual", "remote", "due"] {
            cleared(&store, id)?;
        }
        assert_eq!(store.meta_get("unrelated")?.as_deref(), Some("not JSON"));
    }
    Ok(())
}

#[test]
fn purge_receipt_cleanup_rolls_back_with_the_record() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = fixture(&dir.path().join("library.db"))?;
    seed(&store, "entry", false)?;
    let key = "v1_memory_receipt_rollback";
    let raw = json!({"memory_id":"entry","item":{"content":"private"}}).to_string();
    store.meta_set(key, &raw)?;
    let plan: String = store.connection.query_row(
        &format!("EXPLAIN QUERY PLAN {PURGE_RECEIPTS}"),
        ["entry"],
        |row| row.get(3),
    )?;
    assert!(
        plan.contains("SEARCH meta") && plan.contains("key>?"),
        "{plan}"
    );
    store.connection.execute_batch(
        "CREATE TRIGGER deny_purge BEFORE UPDATE OF content ON memories
         BEGIN SELECT RAISE(ABORT,'denied'); END;",
    )?;
    assert!(store.purge_memory_exact("entry").is_err());
    assert!(store.read_record("entry")?.is_some());
    assert_eq!(store.meta_get(key)?, Some(raw));
    Ok(())
}

#[test]
fn compound_checked_edits_roll_back_together() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = fixture(&dir.path().join("library.db"))?;
    let mut row = seed(&store, "child", false)?;
    let revision = store.memory_revision()?;
    row.payload.title = "edit".into();
    let result = store.write_transaction(|| {
        store.put_record_checked(&row, &revision)?;
        assert_ne!(store.memory_revision()?, revision);
        store.put_record_checked(&row, &revision)
    });
    assert!(result.is_err_and(|error| error.is::<MemorySourceChanged>()));
    assert_eq!(store.memory_revision()?, revision);
    assert_eq!(store.read_record("child")?.unwrap().payload.title, "diary");
    Ok(())
}

#[test]
fn restart_restore_and_permanent_purge() -> Result<()> {
    for legacy in [false, true] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("library.db");
        let store = fixture(&path)?;
        let mut record = seed(&store, "entry", legacy)?;
        record.payload.content.push('!');
        record.payload.parent_id = "new".into();
        store.write_transaction(|| store.put_record(&record))?;
        store.write_transaction(|| {
            assert!(store.forget_record_exact("entry")?);
            Ok(())
        })?;
        assert!(store.active_memory_exact("entry")?.is_none());
        drop(store);
        let store = LocalStore::reopen_partial_fixture(&path)?;
        let mut restored = store.read_record("entry")?.unwrap();
        assert!(restored.deleted);
        assert_eq!(restored.payload.parent_id, "new");
        assert_eq!(restored.payload.content, record.payload.content);
        restored.deleted = false;
        store.put_record(&restored)?;
        assert_eq!(
            store.connection.query_row("SELECT ciphertext FROM memories WHERE id='entry'", [], |row| row.get::<_, String>(0))?,
            if legacy { "legacy" } else { "" }
        );
        restored.deleted = true;
        store.put_record(&restored)?;
        derivatives(&store, "entry")?;
        assert!(store.purge_memory_exact("entry")?);
        let revision = store.memory_revision()?;
        assert!(store.purge_entry("#entry")?);
        assert_eq!(store.memory_revision()?, revision);
        assert!(store.put_record(&record).is_err());
        drop(store);
        cleared(&LocalStore::reopen_partial_fixture(&path)?, "entry")?;
    }
    Ok(())
}

#[test]
fn remote_and_due_share_atomic_cleanup() -> Result<()> {
    for legacy in [false, true] {
        let dir = tempfile::tempdir()?;
        let store = fixture(&dir.path().join("library.db"))?;
        for id in ["active", "recent", "due", "remote"] {
            let mut record = seed(&store, id, legacy)?;
            record.deleted = id != "active";
            if id == "recent" {
                record.updated_at = chrono::Utc::now().to_rfc3339();
            }
            store.put_record(&record)?;
            derivatives(&store, id)?;
        }
        assert!(store.purge_content("active").is_err());
        store.purge_content("remote")?;
        store.connection.execute_batch(
            "CREATE TRIGGER deny_cleanup BEFORE DELETE ON core_artifacts
            BEGIN SELECT RAISE(ABORT,'denied'); END;",
        )?;
        assert!(store.auto_purge_old(30).is_err());
        assert!(store.read_record("due")?.is_some());
        store
            .connection
            .execute_batch("DROP TRIGGER deny_cleanup")?;
        assert_eq!(store.auto_purge_old(30)?, 1);
        assert_eq!(store.auto_purge_old(30)?, 0);
        for id in ["due", "remote"] {
            cleared(&store, id)?;
            assert_eq!(store.updated_at_of(id)?.as_deref(), Some(OLD));
        }
        for id in ["recent", "active"] {
            assert!(store.read_record(id)?.is_some());
            assert!(store
                .connection
                .prepare("SELECT 1 FROM core_artifacts WHERE memory_id=?1")?
                .exists([id])?);
        }
    }
    Ok(())
}

#[test]
fn checked_diary_and_review_are_atomic_across_restart() -> Result<()> {
    for legacy in [false, true] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("library.db");
        let store = fixture(&path)?;
        let mut main = seed(&store, "main", legacy)?;
        let stale = store.memory_revision()?;
        let other = LocalStore::reopen_partial_fixture(&path)?;
        seed(&other, "duplicate", legacy)?;
        main.payload.content = "merged".into();
        let err = store.put_record_checked(&main, &stale).unwrap_err();
        assert!(err.is::<MemorySourceChanged>());
        let revision = store.memory_revision()?;
        let err = store
            .put_diary_record_checked(&main, &revision, &["duplicate", "unknown"])
            .unwrap_err();
        assert!(err.is::<MemorySourceChanged>());
        assert_eq!(store.memory_revision()?, revision);
        assert!(!other.read_record("duplicate")?.unwrap().deleted);
        assert_ne!(
            other.read_record("main")?.unwrap().payload.content,
            "merged"
        );
        store.put_diary_record_checked(&main, &revision, &["duplicate"])?;
        let history = ReviewHistoryRow {
            seq: None,
            entry_id: "main".into(),
            record_revision: format!("sha256:{}", "a".repeat(64)),
            action: "reschedule".into(),
            actor: json!({"kind":"owner_client","id":"owner"}).to_string(),
            happened_at: OLD.into(),
            previous_verification: None,
            next_verification: None,
            previous_review_at: None,
            next_review_at: Some(OLD.into()),
            reason: None,
        };
        main.payload.metadata.review_at = history.next_review_at.clone();
        assert!(store
            .commit_record_review(&revision, &main, &history)
            .is_err());
        assert!(store.review_history("main", 10)?.is_empty());
        store.commit_record_review(&store.memory_revision()?, &main, &history)?;
        drop(other);
        drop(store);
        let store = LocalStore::reopen_partial_fixture(&path)?;
        assert!(store.read_record("duplicate")?.unwrap().deleted);
        let saved = store.read_record("main")?.unwrap();
        assert_eq!(saved.payload.content, "merged");
        assert_eq!(saved.payload.metadata.review_at, history.next_review_at);
        assert_eq!(store.active_diary_entries(None, str::to_owned)?.len(), 1);
        assert!(store.purge_memory_exact("main")?);
        assert_eq!(store.review_history("main", 10)?.len(), 1);
        cleared(&store, "main")?;
    }
    Ok(())
}

#[test]
fn unbound_changes_leave_pending_work_intact() -> Result<()> {
    use crate::transport::MemoryTransport;
    let dir = tempfile::tempdir()?;
    let store = fixture(&dir.path().join("library.db"))?;
    let mut record = seed(&store, "pending", true)?;
    store
        .connection
        .execute("UPDATE memories SET dirty=1 WHERE id='pending'", [])?;
    record.payload.content.clear();
    let revision = store.memory_revision()?;
    assert!(store.put_record_checked(&record, &revision).is_err());
    assert!(!store.forget("pending")?);
    assert!(store.purge_memory_exact("pending").is_err());
    assert_eq!(store.memory_revision()?, revision);
    store
        .connection
        .execute("UPDATE memories SET deleted=1 WHERE id='pending'", [])?;
    let queued = store.outgoing()?;
    assert!(!queued.is_empty());
    assert!(store.purge_content("pending").is_err());
    assert_eq!(store.auto_purge_old(0)?, 0);
    assert_eq!(store.outgoing()?.len(), queued.len());
    assert_eq!(
        store.read_record("pending")?.unwrap().payload.content,
        "body".repeat(200)
    );
    assert_eq!(store.all_dirty()?.len(), 1);
    Ok(())
}

#[test]
fn manual_purge_of_dirty_migrated_record_retains_pending_history() -> Result<()> {
    use crate::transport::local::{PreviewBinding, PreviewUpgrade, StoreScope};
    use crate::{MemoryEngine, SessionKeys};

    for deleted in [false, true] {
        let dir = tempfile::tempdir()?;
        #[cfg(windows)]
        let root = respire_spawn::owner_credential::LocalSpaceNamespace::make_fixture_installation(
            dir.path(),
        )?;
        #[cfg(not(windows))]
        let root = dir.path().canonicalize()?;
        let path = root.join("library.db");
        let keys = SessionKeys::from_urk([12; 32])?;
        let record = LocalRecord {
            id: "entry".into(),
            user: "owner".into(),
            updated_at: OLD.into(),
            deleted,
            payload: serde_json::from_value(json!({
                "kind":"context","tags":"","title":"original","content":"retained original",
                "user":"owner","computer":"fixture","project":"","parent_id":"",
                "updated_at":OLD,"created_at":OLD
            }))?,
        };
        let blob = MemoryEngine::seal_record(&keys, record)?;
        let legacy = LocalStore::open(&path)?;
        assert!(legacy.put_inner(&blob, true)?);
        drop(legacy);
        LocalStore::upgrade_preview(
            &path,
            |_| {
                Ok(PreviewUpgrade {
                    keys: &keys,
                    backup_budget: u64::MAX,
                    binding: PreviewBinding::Bound { epoch: None },
                    uncaptured: &[],
                })
            },
            |_, _| Ok(()),
        )?;
        let store = LocalStore::open_existing(&path)?;
        store.install_store_scope(
            &StoreScope {
                installation: root.clone(),
                profile: root,
                database: path.canonicalize()?,
                generation: uuid::Uuid::new_v4().to_string(),
                space: "parent".into(),
                owner: "owner".into(),
            },
            Some("synthetic"),
        )?;
        derivatives(&store, "entry")?;
        let before = store.outgoing()?;
        assert_eq!(before.len(), 1);
        assert!(store.purge_memory_exact("entry")?);
        assert!(store.read_record("entry")?.is_none());
        let after = store.outgoing()?;
        assert_eq!(after.len(), 2);
        assert_eq!(
            serde_json::to_value(&after[..1])?,
            serde_json::to_value(&before)?
        );
        assert_eq!(
            after[1].parent_op_id.as_deref(),
            Some(before[0].op_id.as_str())
        );
        assert!(after[1].blob.deleted);
        assert!(after[1].blob.ciphertext.is_empty() && after[1].blob.nonce.is_empty());
        assert_eq!(store.all_dirty()?.len(), 1);
        assert!(store.witness_verify()?.intact);
        let revision = store.memory_revision()?;
        assert!(store.purge_memory_exact("entry")?);
        assert_eq!(store.memory_revision()?, revision);
        assert_eq!(
            serde_json::to_value(store.outgoing()?)?,
            serde_json::to_value(&after)?
        );
        drop(store);
        let reopened = LocalStore::open_existing(&path)?;
        assert!(reopened.read_record("entry")?.is_none());
        assert_eq!(
            serde_json::to_value(reopened.outgoing()?)?,
            serde_json::to_value(after)?
        );
    }
    Ok(())
}
