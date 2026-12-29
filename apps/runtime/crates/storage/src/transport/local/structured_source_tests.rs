use super::*;
use crate::transport::protocol::Receipt;

impl LocalStore {
    pub(in crate::transport::local) fn install_structured_source(&self) -> Result<()> {
        let tx = self.connection.unchecked_transaction()?;
        anyhow::ensure!(self.witness_verify()?.intact, "broken witness prefix");
        crate::transport::local::schema::add_structured_columns(&tx)?;
        Self::install_structured_triggers(&tx)?;
        tx.commit()?;
        Ok(())
    }
}

fn counts(store: &LocalStore) -> Result<(i64, i64, u64)> {
    let rotations = store
        .connection
        .query_row("SELECT count(*) FROM rotations", [], |r| r.get(0))?;
    let report = store.witness_verify()?;
    assert!(report.intact, "{report:?}");
    Ok((rotations, store.retrieval_revision()?, report.count))
}

#[test]
fn tail_only_then_counter_and_receipt_across_verified_prefix() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("fixture.db");
    let store = LocalStore::open(&path)?;
    store
        .connection
        .execute("INSERT INTO memories(id,dirty) VALUES('legacy',0)", [])?;
    let prefix = store.witness_verify()?;
    let token = store.memory_revision()?;
    store.install_structured_source()?;
    assert_eq!(store.memory_revision()?, token);
    assert_eq!(store.witness_verify()?.head, prefix.head);
    drop(store);
    let store = reopen_structured_fixture(&path)?;
    let db = &store.connection;
    db.execute_batch(PROBE)?;
    let head = "\u{754c}".repeat(500);
    db.execute(
        "INSERT INTO memories(id,content_head,content,ciphertext,nonce) VALUES('a',?1,?2,'source','nonce')",
        rusqlite::params![head, format!("{head}A")],
    )?;
    assert_eq!(counts(&store)?, (1, 2, 2));
    db.execute(
        "UPDATE memories SET content=?1 WHERE id='a'",
        [format!("{head}B")],
    )?;
    assert_eq!(counts(&store)?, (2, 3, 3));
    assert!(db.query_row(
        "SELECT a.prev=?1 AND a.after_digest LIKE 'v2:%'
        AND a.after_digest=b.before_digest AND b.before_digest<>b.after_digest
        AND b.action='update' AND (SELECT revision FROM retrieval_changes WHERE memory_id='a')=3
        FROM witness_log a JOIN witness_log b ON a.seq=2 AND b.seq=3",
        [prefix.head],
        |r| r.get::<_, bool>(0)
    )?);
    db.execute_batch("UPDATE memories SET recall_count=recall_count+1 WHERE id='a';")?;
    assert_eq!(counts(&store)?, (2, 3, 3));
    let sent = store.outgoing()?;
    assert_eq!(sent.len(), 1);
    let receipt = Receipt {
        op_id: sent[0].op_id.clone(),
        status: "applied".into(),
        stored_rev: 1,
        head_rev: 1,
    };
    assert_eq!(store.acknowledge(&sent, &[receipt], false)?, 1);
    let dirty: bool = db.query_row("SELECT dirty FROM memories WHERE id='a'", [], |r| r.get(0))?;
    assert!(!dirty);
    assert_eq!(counts(&store)?, (2, 3, 3));
    db.execute("UPDATE witness_log SET action='broken' WHERE seq=1", [])?;
    assert_eq!(store.witness_verify()?.broken_at, Some(1));
    assert!(store.install_structured_source().is_err());
    Ok(())
}

const PROBE: &str = "CREATE TEMP TABLE rotations(token TEXT);
    CREATE TEMP TRIGGER observe_revision AFTER UPDATE ON main.meta
    WHEN NEW.key='memory_revision_v1' BEGIN INSERT INTO rotations VALUES(NEW.value); END;";

#[test]
fn structured_fields_and_review_changes_rotate_once() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = LocalStore::open(&dir.path().join("fixture.db"))?;
    store.install_structured_source()?;
    store.meta_set("memory_metadata_v1_enabled", "1")?;
    let db = &store.connection;
    db.execute_batch(PROBE)?;
    db.execute_batch(
        "INSERT INTO memories(id,content,dirty) VALUES('a','body',0);
        UPDATE memories SET content_head='body',embedding=X'01',content=content;",
    )?;
    assert_eq!(counts(&store)?, (1, 1, 1));
    for (index, assignment) in [
        "payload_user=''",
        "payload_updated_at='inner'",
        "emotion=0.25",
        "supersedes='b'",
        "superseded_by='c'",
        r#"see_also='["z","a","z"]'"#,
        r#"extensions='{"unknown":null}'"#,
        "memory_contract=1",
        "summary=''",
        r#"source_refs='["ref"]'"#,
        "valid_until='later'",
        "review_at='now'",
        "artifact='{}'",
        "verification='{}'",
        "title='edit',summary='new'",
        "title='again',summary=NULL,superseded_by=''",
    ]
    .iter()
    .enumerate()
    {
        db.execute(
            &format!("UPDATE memories SET {assignment} WHERE id='a'"),
            [],
        )?;
        let n = index as i64 + 2;
        assert_eq!(counts(&store)?, (n, n, n as u64), "{assignment}");
        assert!(
            db.query_row(
                "SELECT before_digest<>after_digest FROM witness_log WHERE seq=?1",
                [n],
                |r| r.get::<_, bool>(0)
            )?,
            "{assignment}"
        );
    }
    Ok(())
}

#[test]
fn empty_legacy_tuple_soft_delete_restore_and_purge_once() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = LocalStore::open(&dir.path().join("fixture.db"))?;
    store.install_structured_source()?;
    let db = &store.connection;
    db.execute_batch(PROBE)?;
    db.execute_batch(
        "INSERT INTO memories(id,content,superseded_by,dirty) VALUES('a','','b',0);
        UPDATE memories SET deleted=1;
        UPDATE memories SET deleted=0;
        UPDATE memories SET deleted=1;",
    )?;
    assert_eq!(counts(&store)?, (4, 4, 4));
    for _ in 0..2 {
        db.execute_batch("UPDATE memories SET content=NULL,superseded_by='' WHERE id='a';")?;
        assert_eq!(counts(&store)?, (5, 5, 5));
    }
    db.execute_batch("DELETE FROM memories WHERE id='a';")?;
    assert_eq!(counts(&store)?, (6, 6, 6));
    let actions: String = db.query_row(
        "SELECT group_concat(action) FROM (SELECT action FROM witness_log ORDER BY seq)",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(actions, "create,tombstone,restore,tombstone,purge,prune");
    Ok(())
}

// Reopen only this partially prepared SQL fixture; this is not Runtime migration admission.
fn reopen_structured_fixture(path: &std::path::Path) -> Result<LocalStore> {
    let connection = rusqlite::Connection::open(path)?;
    crate::transport::local::register_witness_functions(&connection)?;
    Ok(LocalStore { connection })
}

#[test]
fn failed_trigger_replacement_rolls_back_columns_catalog_and_prefix() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let store = LocalStore::open(&directory.path().join("rollback.db"))?;
    store.connection.execute("INSERT INTO memories(id,dirty) VALUES('prefix',0)", [])?;
    store.connection.execute_batch("DROP TRIGGER witness_source_delete_v1;")?;
    let catalog = || -> Result<Vec<(String, String, Option<String>)>> {
        let mut query = store.connection.prepare("SELECT type,name,sql FROM sqlite_schema ORDER BY type,name")?;
        let rows = query.query_map([], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    };
    let original = catalog()?;
    let prefix = store.witness_verify()?.head;
    let revision = store.memory_revision()?;
    assert!(store.install_structured_source().is_err());
    assert_eq!(catalog()?, original);
    assert_eq!(store.witness_verify()?.head, prefix);
    assert_eq!(store.memory_revision()?, revision);
    assert!(!store.connection.prepare("SELECT 1 FROM pragma_table_info('memories') WHERE name='content'")?.exists([])?);
    Ok(())
}

#[test]
fn reparent_emits_one_attach_and_identical_retry_is_a_noop() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let store = LocalStore::open(&directory.path().join("attach.db"))?;
    store.install_structured_source()?;
    store.connection.execute_batch(PROBE)?;
    store.connection.execute("INSERT INTO memories(id,content,dirty) VALUES('child','body',0)", [])?;
    assert_eq!(counts(&store)?, (1,1,1));
    store.connection.execute("UPDATE memories SET parent_id='parent' WHERE id='child'", [])?;
    assert_eq!(counts(&store)?, (2,2,2));
    assert!(store.connection.query_row(
        "SELECT action='attach' AND before_digest<>after_digest FROM witness_log WHERE seq=2",
        [], |row| row.get::<_, bool>(0))?);
    store.connection.execute("UPDATE memories SET parent_id='parent' WHERE id='child'", [])?;
    assert_eq!(counts(&store)?, (2,2,2));
    Ok(())
}
