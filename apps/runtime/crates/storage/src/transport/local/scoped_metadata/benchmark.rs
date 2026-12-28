use super::LocalStore;
use crate::{MemoryEngine, SessionKeys, StoredMemory};
use anyhow::Result;
use rusqlite::{Connection, StatementStatus};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{cell::RefCell, time::Instant};

fn sealed(
    keys: &SessionKeys,
    id: &str,
    version: usize,
    size: usize,
    hash: &mut Sha256,
) -> Result<StoredMemory> {
    let stamp = format!("2025-01-01T00:00:00.{version:03}Z");
    let body = format!("{id}:{version:03}");
    let input = json!({"id":id,"kind":"Context","tags":[],"title":"fixture",
        "content":body.clone()+&"x".repeat(size-body.len()),"user":"fixture","computer":"local",
        "project":"perf","created_at":"2025-01-01T00:00:00.000Z","updated_at":stamp,
        "emotion":-1.0,"parent_id":""});
    hash.update(serde_json::to_vec(&input)?);
    MemoryEngine::seal_for_indexing(keys, &serde_json::from_value(input)?, "fixture")
}

fn allocation(db: &Connection) -> Result<Value> {
    Ok(db.query_row(
        "SELECT page_count*page_size, freelist_count*page_size
        FROM pragma_page_count,pragma_page_size,pragma_freelist_count",
        [],
        |row| Ok(json!({"db_bytes":row.get::<_,i64>(0)?,"reusable_bytes":row.get::<_,i64>(1)?})),
    )?)
}

thread_local! { static SQL: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) }; }

// Trace only after timing. Replay expanded statements on another untouched ID.
// Unique equality plus a successful match proves exactly one target row visit.
fn plans(store: &mut LocalStore) -> Result<Vec<Value>> {
    store.connection.trace(Some(|sql| {
        SQL.with_borrow_mut(|list| list.push(sql.into()))
    }));
    assert!(store.forget_memory_exact("perf-000998")?);
    store.connection.trace(None);
    let statements = SQL.take();
    let mut reports = Vec::new();
    let tx = store.connection.unchecked_transaction()?;
    for sql in statements {
        if sql.starts_with("--")
            || matches!(sql.split_whitespace().next(), Some("BEGIN" | "COMMIT"))
        {
            continue;
        }
        let probe = sql.replace("perf-000998", "perf-000999");
        let mut explain = tx.prepare(&format!("EXPLAIN QUERY PLAN {probe}"))?;
        let plan = explain
            .query_map([], |row| row.get::<_, String>(3))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        assert_eq!(plan.len(), 1);
        assert!(
            plan[0].starts_with("SEARCH memories USING INDEX sqlite_autoindex_memories_")
                && plan[0].ends_with("(id=?)"),
            "{plan:?}"
        );
        let mut statement = tx.prepare(&probe)?;
        let visits = if statement.readonly() {
            statement
                .query_map([], |_| Ok(()))?
                .collect::<rusqlite::Result<Vec<_>>>()?
                .len()
        } else {
            statement.execute([])?
        };
        let scans = statement.get_status(StatementStatus::FullscanStep);
        assert_eq!((visits, scans), (1, 0));
        reports.push(json!({"statement":sql.split_whitespace().next(),"plan":plan,"visits":visits,"fullscan_steps":scans}));
    }
    tx.rollback()?;
    assert_eq!(reports.len(), 2);
    Ok(reports)
}

#[test]
#[ignore = "isolated #365 storage benchmark"]
fn perf365_writes() -> Result<()> {
    let keys = SessionKeys::from_urk([9; 32])?;
    for count in [1000, 100000] {
        let dir = tempfile::tempdir()?;
        let mut store = LocalStore::open(&dir.path().join("fixture.db"))?;
        let mut hash = Sha256::new();
        store.write_transaction(|| {
            for index in 0..count {
                let row = sealed(&keys, &format!("perf-{index:06}"), 0, 128, &mut hash)?;
                assert!(store.put_synced(&row)?);
            }
            Ok(())
        })?;
        let source = allocation(&store.connection)?;
        let mut runs = Vec::new();
        for run in 0..=5 {
            let mut times = Vec::new();
            for offset in 0..100 {
                let id = format!("perf-{:06}", offset * (count / 100) + run);
                let start = Instant::now();
                let changed = store.forget_memory_exact(&id)?;
                times.push(start.elapsed().as_nanos() as u64);
                assert!(changed);
            }
            if run > 0 {
                let mut sorted = times.clone();
                sorted.sort_unstable();
                runs.push(json!({"ns":times,"p50_ns":sorted[49],"p95_ns":sorted[94]}));
            }
        }
        assert_eq!(store.sync_counts()?.0, 600);
        let queries = plans(&mut store)?;
        println!(
            "PERF365 {}",
            json!({"rows":count,"source":source,"sha256":hex::encode(hash.finalize()),"runs":runs,"queries":queries,"sqlite":rusqlite::version()})
        );
    }
    Ok(())
}

mod queue;
