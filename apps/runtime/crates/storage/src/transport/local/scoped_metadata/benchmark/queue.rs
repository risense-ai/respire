use super::*;
use crate::transport::{
    protocol::{PushRequest, Receipt, BATCH_BYTES},
    MemoryTransport,
};

fn inventory(db: &Connection) -> Result<Value> {
    let mut digest = Sha256::new();
    let mut statement = db.prepare("SELECT * FROM sync_outbox ORDER BY seq")?;
    let columns = statement.column_count();
    let mut rows = statement.query([])?;
    let mut count = 0;
    while let Some(row) = rows.next()? {
        for index in 0..columns {
            use rusqlite::types::ValueRef;
            match row.get_ref(index)? {
                ValueRef::Null => digest.update(b"N"),
                ValueRef::Integer(n) => {
                    digest.update(b"I");
                    digest.update(n.to_le_bytes());
                }
                ValueRef::Text(s) => {
                    digest.update(b"T");
                    digest.update((s.len() as u64).to_le_bytes());
                    digest.update(s);
                }
                _ => anyhow::bail!("unexpected outbox column type"),
            }
        }
        count += 1;
    }
    let bytes: i64 = db.query_row(
        "SELECT coalesce(sum(payload),0) FROM dbstat WHERE name='sync_outbox'",
        [],
        |r| r.get(0),
    )?;
    Ok(json!({"history":count,"live_bytes":bytes,"digest":hex::encode(digest.finalize())}))
}

fn drain(store: &LocalStore) -> Result<Vec<usize>> {
    let mut sizes = Vec::new();
    let mut revision = 0;
    loop {
        let items = store.outgoing()?;
        if items.is_empty() {
            break;
        }
        let request = PushRequest {
            epoch: "fixture".into(),
            items,
        };
        let bytes = serde_json::to_vec(&request)?.len();
        assert!(bytes <= BATCH_BYTES.min(1024 * 1024));
        sizes.push(bytes);
        let receipts: Vec<_> = request
            .items
            .iter()
            .map(|item| {
                revision += 1;
                Receipt {
                    op_id: item.op_id.clone(),
                    status: "applied".into(),
                    stored_rev: revision,
                    head_rev: revision,
                }
            })
            .collect();
        assert_eq!(
            store.acknowledge(&request.items, &receipts, false)?,
            receipts.len()
        );
    }
    assert_eq!(revision, 100);
    store.maintain_sync_storage()?;
    Ok(sizes)
}

#[test]
#[ignore = "isolated #365 large and offline cohorts"]
fn perf365_queue() -> Result<()> {
    let keys = SessionKeys::from_urk([9; 32])?;
    for cohort in ["sendable", "oversized", "unbound", "large"] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("fixture.db");
        let store = LocalStore::open(&path)?;
        let bound = matches!(cohort, "sendable" | "oversized");
        if bound {
            store.begin_sync_epoch("fixture")?;
        }
        let size = if cohort == "sendable" { 65536 } else { 1048576 };
        let mut hash = Sha256::new();
        for version in 1..=100 {
            let id = if cohort == "large" {
                format!("large-{version:03}")
            } else {
                "edited".into()
            };
            let row = sealed(&keys, &id, version, size, &mut hash)?;
            if cohort == "large" {
                assert!(store.put_synced(&row)?);
            } else {
                assert!(store.put(&row)?);
            }
        }
        let peak = inventory(&store.connection)?;
        let before = allocation(&store.connection)?;
        let count = if cohort == "large" { 0 } else { 100 };
        assert_eq!(store.sync_counts()?.0, count);
        assert_eq!(peak["history"], count);
        let mut batches = vec![];
        if cohort == "oversized" {
            assert!(store
                .outgoing()
                .unwrap_err()
                .to_string()
                .contains("exceeds server batch limit"));
        }
        drop(store);
        let store = LocalStore::open_existing(&path)?;
        assert_eq!(inventory(&store.connection)?, peak);
        assert_eq!(store.sync_counts()?.0, count);
        if cohort == "sendable" {
            batches = drain(&store)?;
        } else if cohort == "oversized" {
            assert!(store
                .outgoing()
                .unwrap_err()
                .to_string()
                .contains("exceeds server batch limit"));
        } else if cohort == "large" {
            assert_eq!(store.refresh_status_snapshot()?.local_total, 100);
        }
        let after = inventory(&store.connection)?;
        if cohort == "sendable" {
            assert_eq!(after["history"], 0);
            assert_eq!(after["live_bytes"], 0);
        } else {
            assert_eq!(after, peak);
        }
        println!(
            "PERF365 {}",
            json!({"cohort":cohort,"body_bytes":size,"sha256":hex::encode(hash.finalize()),
            "peak":peak,"before":before,"after":after,"post_db":allocation(&store.connection)?,"batch_bytes":batches})
        );
    }
    Ok(())
}
