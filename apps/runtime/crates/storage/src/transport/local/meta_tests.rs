#![cfg(test)]

use super::*;
use respire_core_sdk::profiles::ACTIVE_SELECTION_KEY;
use rusqlite::types::Value;

fn fixture() -> Result<(tempfile::TempDir, LocalStore)> {
    let dir = tempfile::tempdir()?;
    let store = LocalStore::open(&dir.path().join("metadata.db"))?;
    Ok((dir, store))
}

#[test]
fn only_missing_keys_return_none_even_after_cached_reads() -> Result<()> {
    let (_dir, store) = fixture()?;
    assert_eq!(store.meta_get("key")?, None);
    for value in ["", "text with 🌲 and \0"] {
        store.meta_set("key", value)?;
        assert_eq!(store.meta_get("key")?.as_deref(), Some(value));
    }
    store.connection.execute("DROP TABLE meta", [])?;
    assert!(store.meta_get("key").is_err());
    assert!(store.meta_get("absent").is_err());
    Ok(())
}

#[test]
fn blob_and_invalid_utf8_propagate_sqlite_conversion_errors() -> Result<()> {
    let (_dir, store) = fixture()?;
    store.connection.execute_batch(
        "INSERT INTO meta VALUES ('blob',x'76616c6964'), ('invalid',CAST(x'ff' AS TEXT));",
    )?;
    for key in ["blob", "invalid"] {
        let error = store.meta_get(key).unwrap_err();
        assert!(error.downcast_ref::<rusqlite::Error>().is_some());
    }
    Ok(())
}

#[test]
fn unreadable_epoch_cannot_rebase_a_legacy_parent_or_replace_metadata() -> Result<()> {
    let (_dir, store) = fixture()?;
    store.connection.execute_batch(
        "INSERT INTO sync_outbox(op_id,id,base_rev,parent_op_id,user,ciphertext,nonce,
                                 embedding_enc,updated_at,deleted,state) VALUES
            ('parent','one',4,NULL,'owner','old','iv','v','earlier',0,'legacy'),
            ('child','one',4,'parent','owner','current','iv2','v2','later',0,'pending');
         INSERT INTO meta VALUES ('sync_v2_epoch',x'ff'),('sync_v2_cursor','9');",
    )?;
    // Read every persisted column, including archived operations the outgoing API omits.
    let raw = |sql: &str| -> rusqlite::Result<Vec<Vec<Value>>> {
        let mut stmt = store.connection.prepare(sql)?;
        let columns = stmt.column_count();
        let rows = stmt.query_map([], |row| (0..columns).map(|i| row.get(i)).collect())?;
        rows.collect()
    };
    let queue = "SELECT * FROM sync_outbox ORDER BY seq";
    let meta = "SELECT * FROM meta ORDER BY key";
    let before = (raw(queue)?, raw(meta)?);
    let result = store.begin_sync_epoch_requeued("replacement");
    assert_eq!((raw(queue)?, raw(meta)?), before);
    assert!(result.is_err());
    Ok(())
}

#[test]
fn unreadable_selection_does_not_enable_default_model() -> Result<()> {
    let (_dir, store) = fixture()?;
    assert_eq!(store.retrieval_model()?, "m3");
    store.connection.execute("INSERT INTO meta VALUES (?1,x'ff')", [ACTIVE_SELECTION_KEY])?;
    assert!(store.active_selection().is_err());
    assert!(store.retrieval_model().is_err());
    assert!(store.active_generation_key().is_err());
    Ok(())
}

#[test]
fn maintenance_reports_unreadable_checkpoint_and_keeps_it() -> Result<()> {
    let (_dir, store) = fixture()?;
    let key = "sync_storage_checkpoint_pending";
    store.connection.execute("INSERT INTO meta VALUES (?1,x'01')", [key])?;
    assert!(store.maintain_sync_storage().is_err());
    let bytes: Vec<u8> = store.connection.query_row(
        "SELECT value FROM meta WHERE key=?1", [key], |row| row.get(0),
    )?;
    assert_eq!(bytes, [1]);
    Ok(())
}

#[test]
fn quarantine_and_metadata_gates_keep_their_own_value_rules() -> Result<()> {
    let (_dir, store) = fixture()?;
    let key = "snapshot_sync_quarantine_v1";
    assert_eq!(store.snapshot_quarantine_id()?, None);
    store.ensure_snapshot_sync_allowed()?;
    store.meta_set(key, r#"{"snapshot":"saved"}"#)?;
    assert_eq!(store.snapshot_quarantine_id()?.as_deref(), Some("saved"));
    store.meta_set(key, "{}")?;
    assert!(store.snapshot_quarantine_id().is_err());
    assert!(store.ensure_snapshot_sync_allowed().is_err());
    store.connection.execute_batch(
        "INSERT OR REPLACE INTO meta VALUES
            ('snapshot_sync_quarantine_v1',x'ff'), ('memory_metadata_v1_enabled',x'31');",
    )?;
    assert!(store.snapshot_quarantine_id().is_err());
    assert!(store.ensure_snapshot_sync_allowed().is_err());
    assert!(store.memory_metadata_v1_enabled().is_err());
    Ok(())
}
