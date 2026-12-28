//! Preview only. Admission owns the supported schema. Keep backup equality exact,
//! even for derived rows that conversion may regenerate.
use super::WitnessReport;
use anyhow::{ensure, Result};
use rusqlite::{types::ValueRef, Connection, Row};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub(super) mod history;
pub(super) mod parity;
#[cfg(test)]
mod tests;

// #362 common catalog. Optional diary and detached archive tables are handled below.
const REQUIRED: &[&str] = &[
    "memories",
    "memory_chunks",
    "core_artifacts",
    "meta",
    "retrieval_generations",
    "retrieval_revision",
    "retrieval_changes",
    "review_history",
    "access_grants",
    "query_log",
    "query_feedback",
    "recall_pairs",
    "skill_runs",
    "entry_audit",
    "witness_log",
    "sqlite_sequence",
    "sync_base",
    "sync_outbox",
    "sync_inbox",
    "sync_remote_heads",
    "sync_conflict_analysis",
    "sync_recovery_intents",
    "sync_resolution_outbox",
    "sync_resolutions",
];

#[derive(PartialEq)]
struct Fingerprint {
    keys: Vec<String>,
    columns: Vec<String>,
    rows: u64,
    digest: [u8; 32],
}

#[derive(PartialEq)]
pub(super) struct Manifest {
    version: i64,
    schema: Fingerprint,
    retained: BTreeMap<String, Fingerprint>,
    derived: BTreeMap<String, Fingerprint>,
}

/// Callback for publish_verified_before_ddl, also usable on a read-only backup.
pub(super) fn read(db: &Connection) -> Result<Manifest> {
    scan(db, &[], |_, _| Ok(()))
}

// Parity checks these three tables separately, including normalized queue state.
// Keep the complete catalog and witness check while scanning the other rows.
fn read_parity_remainder(db: &Connection) -> Result<Manifest> {
    scan_catalog(
        db,
        REQUIRED,
        &[],
        &["memories", "meta", "sync_outbox"],
        |_, _| Ok(()),
    )
}

/// Run under the conversion transaction. The caller verifies candidate DDL and
/// structured additions separately. Refuse any unapproved legacy row delta.
#[cfg(test)]
pub(super) fn verify_retained(
    source: &Manifest,
    tx: &rusqlite::Transaction<'_>,
    verified_additions: &[(&str, &str)],
) -> Result<()> {
    for &(table, column) in verified_additions {
        ensure!(
            matches!(table, "memories" | "sync_outbox")
                && source.retained[table]
                    .columns
                    .iter()
                    .all(|old| old != column),
            "invalid migration column exemption"
        );
    }
    let target = scan(tx, verified_additions, |_, _| Ok(()))?;
    ensure!(
        source.retained == target.retained,
        "migration authority mismatch"
    );
    Ok(())
}

/// Only for the pinned pre-witness catalog, before any additive DDL.
pub(super) fn read_historical(db: &Connection) -> Result<Manifest> {
    const HISTORICAL: &[&str] = &[
        "memories",
        "memory_chunks",
        "meta",
        "sync_remote_heads",
        "sync_outbox",
        "query_log",
        "sqlite_sequence",
    ];
    scan_catalog(db, HISTORICAL, &[], &[], |_, _| Ok(()))
}

fn scan(
    db: &Connection,
    additions: &[(&str, &str)],
    visit: impl FnMut(&str, &Row<'_>) -> Result<()>,
) -> Result<Manifest> {
    scan_catalog(db, REQUIRED, additions, &[], visit)
}

fn scan_catalog(
    db: &Connection,
    required: &[&str],
    additions: &[(&str, &str)],
    skip_rows: &[&str],
    mut visit: impl FnMut(&str, &Row<'_>) -> Result<()>,
) -> Result<Manifest> {
    let snapshot = db
        .is_autocommit()
        .then(|| db.unchecked_transaction())
        .transpose()?;
    let version = db.query_row("PRAGMA main.user_version", [], |r| r.get(0))?;
    let mut tables = Vec::new();
    let schema = fingerprint(
        db,
        "SELECT type,name,tbl_name,sql FROM main.sqlite_schema ORDER BY type,name",
        &[],
        &[],
        |row| {
            if row.get_ref(0)?.as_str()? == "table" {
                tables.push(row.get::<_, String>(1)?);
            }
            Ok(())
        },
    )?;
    ensure!(
        required.iter().all(|name| tables.iter().any(|t| t == name)),
        "missing migration table"
    );
    let mut retained = BTreeMap::new();
    let mut derived = BTreeMap::new();
    for name in tables {
        let group = match name.as_str() {
            "retrieval_generations"
            | "retrieval_revision"
            | "retrieval_changes"
            | "diary_sources"
            | "memory_link_index" | "diary_artifacts" => &mut derived,
            "snapshot_key_check" => &mut retained,
            table if required.contains(&table) => &mut retained,
            _ => anyhow::bail!("unclassified migration table"),
        };
        if skip_rows.contains(&name.as_str()) {
            continue;
        }
        let keys = if name == "sqlite_sequence" {
            // SQLite leaves its sequence register unconstrained.
            let ambiguous: bool = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM main.sqlite_sequence GROUP BY name HAVING count(*)>1)",
                [],
                |r| r.get(0),
            )?;
            ensure!(!ambiguous, "duplicate sequence identity");
            vec!["name".to_owned()]
        } else {
            db.prepare("SELECT name FROM pragma_table_info(?1,'main') WHERE pk>0 ORDER BY pk")?
                .query_map([&name], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        ensure!(!keys.is_empty(), "missing migration key in {name}");
        let order = keys
            .iter()
            .map(|key| format!("\"{}\"", key.replace('"', "\"\"")))
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!("SELECT * FROM main.\"{name}\" ORDER BY {order}");
        let skip: Vec<_> = additions
            .iter()
            .filter_map(|&(table, column)| (table == name).then_some(column))
            .collect();
        let data = fingerprint(db, &sql, &keys, &skip, |row| visit(&name, row))?;
        group.insert(name, data);
    }
    if required.contains(&"witness_log") {
        ensure!(WitnessReport::verify(db)?.intact, "invalid migration witness prefix");
    }
    if let Some(tx) = snapshot {
        tx.commit()?;
    }
    Ok(Manifest {
        version,
        schema,
        retained,
        derived,
    })
}

// Frame variable-width cells and distinguish every SQLite storage class before
// decoding. Stream one row at a time, including the key itself in the digest.
fn fingerprint(
    db: &Connection,
    sql: &str,
    keys: &[String],
    skip: &[&str],
    mut visit: impl FnMut(&Row<'_>) -> Result<()>,
) -> Result<Fingerprint> {
    let mut stmt = db.prepare(sql)?;
    let names = stmt.column_names();
    ensure!(
        skip.iter().all(|column| names.contains(column)),
        "missing verified addition"
    );
    let (cells, columns): (Vec<_>, Vec<_>) = names
        .into_iter()
        .enumerate()
        .filter(|(_, name)| !skip.contains(name))
        .map(|(index, name)| (index, name.to_owned()))
        .unzip();
    let indices = keys
        .iter()
        .map(|key| stmt.column_index(key))
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut digest = Sha256::new();
    let mut rows = 0;
    let mut cursor = stmt.query([])?;
    while let Some(row) = cursor.next()? {
        for &index in &indices {
            ensure!(
                row.get_ref(index)? != ValueRef::Null,
                "null migration identity"
            );
        }
        for &index in &cells {
            match row.get_ref(index)? {
                ValueRef::Null => digest.update(b"N"),
                ValueRef::Integer(n) => {
                    digest.update(b"I");
                    digest.update(n.to_le_bytes());
                }
                ValueRef::Real(n) => {
                    digest.update(b"R");
                    digest.update(n.to_le_bytes());
                }
                value @ (ValueRef::Text(bytes) | ValueRef::Blob(bytes)) => {
                    digest.update(if matches!(value, ValueRef::Text(_)) {
                        b"T"
                    } else {
                        b"B"
                    });
                    digest.update((bytes.len() as u64).to_le_bytes());
                    digest.update(bytes);
                }
            }
        }
        visit(row)?;
        rows += 1;
    }
    Ok(Fingerprint {
        keys: keys.to_vec(),
        columns,
        rows,
        digest: digest.finalize().into(),
    })
}
