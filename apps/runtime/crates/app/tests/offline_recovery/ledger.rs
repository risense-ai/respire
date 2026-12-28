#![cfg(test)]

//! Expected effects come from offline inputs and the schedule, never the peer's decisions.
use super::*;
use std::collections::HashSet;

pub fn record(n: usize, deleted: bool) -> LocalRecord {
    let stamp = format!("2025-01-01T00:00:00.{n:03}Z");
    LocalRecord {
        id: "shared".into(),
        user: "routing".into(),
        updated_at: stamp.clone(),
        deleted,
        payload: serde_json::from_value(json!({
            "title":"offline", "kind":"context", "user":"author", "importance":"normal",
            "content":format!("{}-{n}", "\u{1f332}".repeat(520)), "tags":"a,b", "computer":"fixture",
            "project":"sync", "created_at":"2025-01-01T00:00:00Z", "updated_at":stamp,
            "parent_id":"root", "emotion":0.25, "see_also":["z","a"]
        })).unwrap(),
    }
}

pub fn visible(db: &LocalStore, expected: &LocalRecord) -> Result<()> {
    let actual = db.read_record(&expected.id)?.unwrap();
    assert_eq!(actual.id, expected.id);
    assert_eq!(actual.user, expected.user);
    assert_eq!(actual.updated_at, expected.updated_at);
    assert_eq!(actual.deleted, expected.deleted);
    assert_eq!(json!(actual.payload), json!(expected.payload));
    Ok(())
}

pub fn wire(keys: &SessionKeys, blob: &StoredMemory, expected: &LocalRecord) -> Result<()> {
    assert_eq!(blob.id, expected.id);
    assert_eq!(blob.user, expected.user);
    assert_eq!(blob.updated_at, expected.updated_at);
    assert_eq!(blob.deleted, expected.deleted);
    let raw = keys.decrypt_content(&blob.ciphertext, &blob.nonce)?;
    assert_eq!(
        serde_json::from_str::<Value>(&raw)?,
        json!(expected.payload)
    );
    Ok(())
}

pub fn replay(keys: &SessionKeys, peer: &Peer, expected: &[(&LocalRecord, &str)]) -> Result<()> {
    assert_eq!(peer.events.len(), expected.len());
    let mut seen = HashSet::new();
    for (i, (event, (edit, status))) in peer.events.iter().zip(expected).enumerate() {
        assert_eq!(event.rev, i as i64 + 1);
        assert_eq!(&event.status, status);
        if peer.epoch.is_empty() {
            assert!(event.op_id.is_none());
        } else {
            assert!(seen.insert(event.op_id.as_ref().unwrap()));
        }
        wire(keys, &event.blob, edit)?;
    }
    Ok(())
}

pub fn retained(
    history: &[Value],
    keys: &SessionKeys,
    epoch: &str,
    rev: i64,
    status: &str,
    expected: &LocalRecord,
) -> Result<()> {
    let mut rows = history
        .iter()
        .filter(|row| row["epoch"] == epoch && row["rev"] == rev);
    let row = rows.next().unwrap();
    assert!(rows.next().is_none());
    assert_eq!(row["status"], status);
    wire(
        keys,
        &serde_json::from_value(row["blob"].clone())?,
        expected,
    )
}

pub fn rebuilt(path: &Path, before: &[Operation], after: &[Operation]) -> Result<()> {
    // sync_history exposes versions but omits the archived parent and base.
    let reader =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut archived = reader.prepare(
        "SELECT parent_op_id, base_rev, ciphertext, nonce FROM sync_outbox
         WHERE op_id=?1 AND state LIKE 'rebased:%'",
    )?;
    assert_eq!(before.len(), after.len());
    let mut ids: HashSet<_> = before.iter().map(|op| &op.op_id).collect();
    assert_eq!(ids.len(), before.len());
    let mut parent = None;
    for (old, new) in before.iter().zip(after) {
        archived.query_row([&old.op_id], |row| {
            assert_eq!(row.get::<_, Option<String>>(0)?, old.parent_op_id);
            assert_eq!(row.get::<_, Option<i64>>(1)?, old.base_rev);
            assert_eq!(row.get::<_, String>(2)?, old.blob.ciphertext);
            assert_eq!(row.get::<_, String>(3)?, old.blob.nonce);
            Ok(())
        })?;
        assert!(ids.insert(&new.op_id));
        assert_eq!(new.base_rev, None);
        assert_eq!(new.parent_op_id.as_ref(), parent);
        assert_eq!(json!(new.blob), json!(old.blob));
        parent = Some(&new.op_id);
    }
    Ok(())
}
