//! Historical rich rows remain intact when Core cannot interpret their metadata.
#![cfg(test)]

use super::*;
use respire_app::transport::local::LocalStore;
use rusqlite::{types::Value as SqlValue, Connection, OpenFlags};

pub(super) const TEST: &str = "runtime_http::v1::operations::tests::rich_read_tests::unsupported_rich_row_is_a_nonretryable_conflict_on_production_router";
const KNOWN: &str = "00000000-0000-4000-8000-000000000001";
const UNKNOWN: &str = "00000000-0000-4000-8000-000000000002";
const NEIGHBOR: &str = "00000000-0000-4000-8000-000000000003";

#[test]
fn unsupported_rich_row_is_a_nonretryable_conflict_on_production_router() -> Result<()> {
    production_router_fixture(TEST)
}

fn fixture() -> Value {
    serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../test-cases/fixtures/db/rich-read-historical.json"
    )))
    .unwrap()
}

fn remove_future(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            fields.remove("future");
            fields.values_mut().for_each(remove_future);
        }
        Value::Array(values) => values.iter_mut().for_each(remove_future),
        _ => {}
    }
}

pub(super) fn seed(store: &LocalStore) -> Result<()> {
    let source = fixture();
    assert_eq!(source["markers"].as_array().unwrap().len(), 55);
    let unknown = source["payload"].clone();
    let mut known = unknown.clone();
    remove_future(&mut known);
    for (id, payload) in [(KNOWN, known), (UNKNOWN, unknown)] {
        store.put_record(&respire_protocol::LocalRecord {
            id: id.into(),
            user: "local".into(),
            updated_at: "outer".into(),
            deleted: false,
            payload: serde_json::from_value(payload)?,
        })?;
    }
    let basic = super::super::super::writes::new_entry(
        "author".into(),
        "neighbor".into(),
        "healthy neighbor".into(),
    );
    let mut row = respire_protocol::LocalRecord::from_entry(&basic, "local");
    row.id = NEIGHBOR.into();
    store.put_record(&row)?;
    Ok(())
}

fn snapshot() -> Result<(Vec<Vec<SqlValue>>, String, Value)> {
    let path = service::database_path(&service::data_dir())?;
    let db = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut query = db.prepare("SELECT * FROM memories ORDER BY id")?;
    let width = query.column_count();
    let rows = query
        .query_map([], |row| (0..width).map(|i| row.get(i)).collect())?
        .collect::<rusqlite::Result<Vec<Vec<SqlValue>>>>()?;
    let store = LocalStore::open_read_only(&path)?;
    Ok((
        rows,
        store.memory_revision()?,
        serde_json::to_value(store.witness_verify()?)?,
    ))
}

async fn get(app: &Router, id: &str, status: StatusCode) -> Result<Value> {
    json_response(
        request(app, "GET", &format!("/v1/memories/{id}"), Some(TOKEN)).await?,
        status,
    )
    .await
}

pub(super) async fn check(app: &Router) -> Result<()> {
    let before = snapshot()?;
    let known = get(app, KNOWN, StatusCode::OK).await?;
    assert_eq!(known["content"], fixture()["payload"]["content"]);
    assert!(known["evidence"]["record_revision"]
        .as_str()
        .unwrap()
        .starts_with("sha256:"));
    assert_eq!(
        get(app, NEIGHBOR, StatusCode::OK).await?["content"],
        "healthy neighbor"
    );
    let problem = get(app, UNKNOWN, StatusCode::CONFLICT).await?;
    assert_eq!(problem["code"], "unsupported_metadata");
    assert_eq!(problem["retryable"], false);
    assert!(problem.get("phase").is_none());
    for marker in fixture()["markers"].as_array().unwrap() {
        assert!(!problem.to_string().contains(marker.as_str().unwrap()));
    }
    assert_eq!(
        get(app, NEIGHBOR, StatusCode::OK).await?["content"],
        "healthy neighbor"
    );
    let health = json_response(
        request(app, "GET", "/v1/health", Some(TOKEN)).await?,
        StatusCode::OK,
    )
    .await?;
    assert_eq!(health["store_ready"], true);
    let refused = send(
        app,
        "PATCH",
        &format!("/v1/memories/{UNKNOWN}"),
        Some(TOKEN),
        Some(json!({"title":"unsupported row must not change"})),
    )
    .await?;
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
    assert_eq!(snapshot()?, before);

    // An actual malformed stored value remains a store error, not a row conflict.
    let db = Connection::open(service::database_path(&service::data_dir())?)?;
    respire_app::transport::local::register_witness_functions(&db)?;
    db.execute(
        "UPDATE memories SET artifact=?2 WHERE id=?1",
        rusqlite::params![KNOWN, r#""raw-private-malformed-marker""#],
    )?;
    let malformed = snapshot()?;
    let problem = get(app, KNOWN, StatusCode::SERVICE_UNAVAILABLE).await?;
    assert_eq!(problem["code"], "runtime_unavailable");
    assert_eq!(problem["retryable"], true);
    assert!(!problem.to_string().contains("raw-private-malformed-marker"));
    assert_eq!(snapshot()?, malformed);
    assert_eq!(
        get(app, NEIGHBOR, StatusCode::OK).await?["content"],
        "healthy neighbor"
    );
    Ok(())
}
