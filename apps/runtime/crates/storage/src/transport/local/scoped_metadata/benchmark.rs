#![cfg(test)]

use super::LocalStore;
use crate::transport::local::{entries::DUE_RECORDS, StoreScope};
use crate::{MemoryEngine, SessionKeys, StoredMemory};
use anyhow::Result;
use rusqlite::{Connection, StatementStatus};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{cell::RefCell, time::Instant};

mod queue_metrics;
use queue_metrics::{allocation, inventory, queue_input};

fn sealed(
    keys: &SessionKeys,
    id: &str,
    version: usize,
    size: usize,
    hash: &mut Sha256,
) -> Result<StoredMemory> {
    let input = queue_input(id, version, size);
    hash.update(serde_json::to_vec(&input)?);
    MemoryEngine::seal_for_indexing(keys, &serde_json::from_value(input)?, "fixture")
}

thread_local! { static SQL: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) }; }

// Trace only after timing. Replay expanded statements on another untouched ID.
// Count top-level matches, not trigger or subquery loop iterations. The shape
// probe has a nominal SCAN plan but LIMIT 0 must execute zero full-scan steps.
fn plans(store: &mut LocalStore, bound: bool) -> Result<Vec<Value>> {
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
        let shape = sql == "SELECT * FROM memories LIMIT 0";
        if !shape {
            assert!(
                plan.iter()
                    .any(|step| step.starts_with("SEARCH memories USING ")
                        && step.ends_with("(id=?)")
                        || step.starts_with("SEARCH meta USING ") && step.ends_with("(key=?)")),
                "{plan:?}"
            );
            for step in &plan {
                assert!(
                    step == "SCAN CONSTANT ROW"
                        || step.starts_with("SCALAR SUBQUERY ")
                        || step.starts_with("SEARCH ")
                            && (step.ends_with("(id=?)") || step.ends_with("(key=?)")),
                    "{plan:?}"
                );
            }
        }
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
        assert_eq!((visits, scans), (usize::from(!shape), 0), "{plan:?}");
        reports.push(json!({"statement":sql.split_whitespace().next(),"plan":plan,"visits":visits,"fullscan_steps":scans}));
    }
    tx.rollback()?;
    assert_eq!(reports.len(), if bound { 7 } else { 5 });
    assert_eq!(store.sync_counts()?.0, if bound { 601 } else { 0 });
    assert!(!store.read_record("perf-000999")?.unwrap().deleted);
    Ok(reports)
}

#[test]
#[ignore = "isolated #365 storage benchmark"]
fn perf365_writes() -> Result<()> {
    let keys = SessionKeys::from_urk([9; 32])?;
    for bound in [true, false] {
        for count in [1000, 100000] {
            let dir = tempfile::tempdir()?;
            let path = dir.path().join("fixture.db");
            let mut store = LocalStore::create_preview(&path)?;
            let root = dir.path().canonicalize()?;
            store.install_store_scope(
                &StoreScope {
                    installation: root.clone(),
                    profile: root,
                    database: path.canonicalize()?,
                    generation: "one".into(),
                    space: "perf".into(),
                    owner: "fixture".into(),
                },
                bound.then_some("offline"),
            )?;
            let mut hash = Sha256::new();
            store.write_transaction(|| {
                for index in 0..count {
                    let row = sealed(&keys, &format!("perf-{index:06}"), 0, 128, &mut hash)?;
                    store.write_received(&keys, &MemoryEngine::open_record(&keys, &row)?)?;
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
            assert_eq!(store.sync_counts()?.0, if bound { 600 } else { 0 });
            let queries = plans(&mut store, bound)?;
            let expiry = expiry_plan(&store.connection, "2099-01-01", if bound { 0 } else { 601 })?;
            let mut medians = json!({});
            for key in ["p50_ns", "p95_ns"] {
                let mut values: Vec<_> =
                    runs.iter().map(|run| run[key].as_u64().unwrap()).collect();
                values.sort_unstable();
                medians[key] = json!(values[2]);
            }
            println!(
                "PERF365 {}",
                json!({
                    "rows":count, "bound":bound, "medians":medians, "source":source,
                    "sha256":hex::encode(hash.finalize()), "runs":runs, "expiry":expiry,
                    "queries":queries, "sqlite":rusqlite::version()
                })
            );
            #[cfg(all(windows, target_arch = "x86_64"))]
            {
                let budgets: Value = serde_json::from_str(include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../../../test-cases/fixtures/db/perf/budgets.json"
                )))?;
                let caps = &budgets["windowsX64"][count.to_string()];
                for key in ["p50_ns", "p95_ns"] {
                    assert!(
                        medians[key].as_u64().unwrap() <= caps[key].as_u64().unwrap(),
                        "{count} bound={bound}: {medians} vs {caps}"
                    );
                }
            }
        }
    }
    Ok(())
}

fn expiry_plan(db: &Connection, cutoff: &str, expected: usize) -> Result<Value> {
    let plan = db
        .prepare(&format!("EXPLAIN QUERY PLAN {DUE_RECORDS}"))?
        .query_map([cutoff], |row| row.get::<_, String>(3))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut statement = db.prepare(DUE_RECORDS)?;
    let ids = statement
        .query_map([cutoff], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let scans = statement.get_status(StatementStatus::FullscanStep);
    assert_eq!(ids.len(), expected);
    assert_eq!(scans, 0, "{plan:?}");
    assert_eq!(plan.len(), 1);
    assert!(
        plan[0].starts_with("SEARCH memories USING INDEX memory_expiry"),
        "{plan:?}"
    );
    Ok(json!({"plan":plan,"matches":ids.len(),"fullscan_steps":scans}))
}

#[test]
fn preview_expiry_range() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("expiry.db");
    let store = LocalStore::create_preview(&path)?;
    store.write_transaction(|| {
        for index in 0..1000 {
            let input = queue_input(&format!("perf-{index:06}"), 0, 128);
            let mut record = respire_protocol::LocalRecord::from_entry(
                &serde_json::from_value(input)?,
                "fixture",
            );
            record.deleted = index < 3;
            if index == 0 {
                record.updated_at = "2025-01-01T01:00:00+01:00".into();
            }
            if index == 1 {
                record.updated_at = "2024-12-31T23:30:00-01:00".into();
            }
            super::super::structured_record::write(&store.connection, &record, Some(false))?;
        }
        Ok(())
    })?;
    drop(store);
    let store = LocalStore::open_preview(&path)?;
    expiry_plan(&store.connection, "2025-01-01T00:00:00Z", 2)?;
    assert_eq!(store.auto_purge_old(0)?, 3);
    assert_eq!(store.auto_purge_old(0)?, 0);
    Ok(())
}

mod queue;
