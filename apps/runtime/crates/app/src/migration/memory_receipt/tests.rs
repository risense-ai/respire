use super::*;
use crate::{memory::model::LocalRecord, transport::local::LocalStore, MemoryTransport};
use rusqlite::Connection;
use serde_json::{json, Value};

fn legacy(keys: &SessionKeys, op: &str, revision: Option<&str>) -> Result<(String, String)> {
    let stamp = "2025-01-01T00:00:00.000Z";
    let snapshot = MemoryEngine::seal_record(
        keys,
        LocalRecord {
            id: "memory".into(),
            user: "owner".into(),
            updated_at: stamp.into(),
            deleted: false,
            payload: serde_json::from_value(json!({
                "kind":"context", "tags":"a,b", "title":"old", "content":"original body",
                "parent_id":"stale", "user":"owner", "computer":"device", "project":"project",
                "created_at":stamp, "updated_at":stamp, "see_also":["z","y"], "importance":"important"
            }))?,
        },
    )?;
    let key = format!("v1_memory_receipt_{:x}", Sha256::digest(op.as_bytes()));
    let raw = serde_json::to_string_pretty(&json!({
        "operation_id":op, "idempotency_key":null, "fingerprint":"a".repeat(64),
        "outcome":"committed", "memory_id":"memory", "record_revision":revision,
        "committed_at":stamp, "snapshot":snapshot, "parent_id":"captured"
    }))?;
    Ok((key, raw))
}

fn read(db: &Connection, key: &str) -> Result<String> {
    Ok(
        db.query_row("SELECT value FROM meta WHERE key=?1", [key], |row| {
            row.get(0)
        })?,
    )
}

#[test]
fn offline_item_survives_head_edit_and_deletion() -> Result<()> {
    use crate::transport::local::{PreviewBinding, PreviewUpgrade};
    let dir = tempfile::tempdir()?;
    #[cfg(windows)]
    let root = respire_spawn::owner_credential::LocalSpaceNamespace::make_fixture_installation(
        dir.path(),
    )?;
    #[cfg(not(windows))]
    let root = dir.path().canonicalize()?;

    let revision = format!("sha256:{}", "1".repeat(64));
    for (deleted, evidence) in [(false, Some(revision.as_str())), (true, None)] {
        let op = if deleted { "deleted op" } else { "edited op" };
        let path = root.join(if deleted { "deleted.db" } else { "edited.db" });
        let (key, original) = {
            let keys = SessionKeys::from_urk([7; 32])?;
            let (key, raw) = legacy(&keys, op, evidence)?;
            let store = LocalStore::open(&path)?;
            let receipt: Value = serde_json::from_str(&raw)?;
            let mut head: StoredMemory = serde_json::from_value(receipt["snapshot"].clone())?;
            head.local_parent_id = "captured".into();
            assert!(store.put(&head)?);
            store.meta_set(&key, &raw)?;
            store.meta_set("v1XmemoryXreceiptXother", " untouched ")?;
            let mut entry = MemoryEngine::open(&keys, &head)?;
            entry.content = "new body".into();
            entry.updated_at = "2025-01-02T00:00:00.000Z".into();
            let edited = MemoryEngine::seal_for_indexing(&keys, &entry, "owner")?;
            assert!(store.put(&edited)?);
            if deleted {
                assert!(store.purge_memory_exact("memory")?);
            }
            drop(store);
            let prepare = |_: &Connection| {
                Ok(PreviewUpgrade {
                    keys: &keys,
                    backup_budget: u64::MAX,
                    binding: PreviewBinding::Bound { epoch: None },
                    uncaptured: &[],
                })
            };
            assert!(LocalStore::upgrade_preview(&path, prepare, convert_v1_memory_receipts)?.is_some());
            assert!(LocalStore::upgrade_preview(&path, prepare, convert_v1_memory_receipts)?.is_none());
            (key, raw)
        };
        let db = Connection::open(&path)?;
        let raw = read(&db, &key)?;
        let receipt: Value = serde_json::from_str(&raw)?;
        let mut expected = json!({
            "id":"memory", "title":"old", "category":"context", "tags":["a","b"],
            "content":"original body", "parent_id":"captured", "project":"project",
            "created_at":"2025-01-01T00:00:00.000Z", "updated_at":"2025-01-01T00:00:00.000Z",
            "importance":"important", "supersedes":"", "superseded_by":"", "see_also":["z","y"],
            "memory_contract":0, "summary":null, "source_refs":[], "valid_until":null
        });
        if let Some(value) = evidence {
            expected["evidence"] = json!({"record_revision":value});
        }
        if deleted {
            assert_eq!(receipt["purged"], true);
            assert!(receipt.get("item").is_none());
        } else {
            assert_eq!(receipt["item"], expected);
        }
        assert_eq!(receipt["operation_id"], op);
        assert!(raw.starts_with(&original[..original.len() - 1]));
        assert_eq!(read(&db, "v1XmemoryXreceiptXother")?, " untouched ");
    }
    Ok(())
}

#[test]
fn invalid_receipts_abort_the_callers_upgrade() -> Result<()> {
    let keys = SessionKeys::from_legacy_urk([2; 32])?;
    let (key, raw) = legacy(&keys, "op", None)?;
    let mut db = Connection::open_in_memory()?;
    db.execute_batch("CREATE TABLE memories(id,deleted,ciphertext,nonce); CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL)")?;
    db.execute("INSERT INTO meta VALUES(?1,?2)", (&key, &raw))?;
    db.execute("INSERT INTO meta VALUES('v1_memory_receipt_z','{')", [])?;
    let tx = db.transaction()?;
    assert!(convert_v1_memory_receipts(&tx, &keys).is_err());
    assert_ne!(read(&tx, &key)?, raw);
    tx.rollback()?;
    assert_eq!(read(&db, &key)?, raw);
    assert!(convert(&key, &raw, &SessionKeys::from_urk([3; 32])?, false).is_err());
    assert!(convert("v1_memory_receipt_wrong", &raw, &keys, false).is_err());
    assert!(convert(
        &key,
        &raw.replacen('{', r#"{"memory_id":"memory","#, 1),
        &keys,
        false
    )
    .is_err());
    let mut invalid: Value = serde_json::from_str(&raw)?;
    let snapshot = &invalid["snapshot"];
    let positional = json!([
        snapshot["id"],
        snapshot["user"],
        snapshot["ciphertext"],
        snapshot["nonce"],
        snapshot["embedding_enc"],
        snapshot["updated_at"],
        snapshot["deleted"]
    ]);
    let mut array = invalid.clone();
    array["snapshot"] = positional;
    assert!(convert(&key, &array.to_string(), &keys, false).is_err());
    invalid["snapshot"]["id"] = json!("another");
    assert!(convert(&key, &invalid.to_string(), &keys, false).is_err());
    Ok(())
}

#[test]
fn valid_json_with_changed_receipt_body_aborts_before_commit() -> Result<()> {
    use crate::transport::local::{PreviewBinding, PreviewUpgrade};
    let dir = tempfile::tempdir()?;
    #[cfg(windows)]
    let root = respire_spawn::owner_credential::LocalSpaceNamespace::make_fixture_installation(
        dir.path(),
    )?;
    #[cfg(not(windows))]
    let root = dir.path().canonicalize()?;
    let path = root.join("legacy.db");
    let keys = SessionKeys::from_urk([7; 32])?;
    let (key, raw) = legacy(&keys, "historical op", None)?;
    let store = LocalStore::open(&path)?;
    store.meta_set(&key, &raw)?;
    drop(store);
    let prepare = |_: &Connection| {
        Ok(PreviewUpgrade {
            keys: &keys,
            backup_budget: u64::MAX,
            binding: PreviewBinding::Bound { epoch: None },
            uncaptured: &[],
        })
    };
    let result = LocalStore::upgrade_preview(&path, prepare, |tx, keys| {
        convert_v1_memory_receipts(tx, keys)?;
        tx.execute(
            "UPDATE meta SET value=replace(value,'original body','modified body') WHERE key=?1",
            [&key],
        )?;
        Ok(())
    });
    assert_eq!(result.unwrap_err().to_string(), "metadata mismatch");
    let db = Connection::open(&path)?;
    assert_eq!(read(&db, &key)?, raw);
    assert!(LocalStore::upgrade_preview(&path, prepare, convert_v1_memory_receipts)?.is_some());
    assert!(db.prepare("SELECT 1 FROM meta INDEXED BY memory_receipt_by_id WHERE key GLOB 'v1_memory_receipt_*'
        AND json_extract(value,'$.memory_id')='memory' AND json_extract(value,'$.item.content')='original body'")?.exists([])?);
    assert!(LocalStore::upgrade_preview(&path, prepare, convert_v1_memory_receipts)?.is_none());
    Ok(())
}
