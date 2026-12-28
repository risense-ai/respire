#![cfg(test)]

use super::*;
use respire_app::transport::local::StoreScope;
use respire_protocol::LocalRecord;
use std::path::Path;

pub const TAIL: &str = "beyond500Canary386";
pub const AUTH: &str = "synthetic386Authorization";
pub const TIME: &str = "2025-01-01T00:00:00.000Z";

pub fn keys() -> Result<SessionKeys> {
    SessionKeys::from_urk([86; 32])
}

pub fn library(path: &Path) -> Result<LocalStore> {
    let store = LocalStore::create_preview(path)?;
    let root = path.parent().unwrap().canonicalize()?;
    store.install_store_scope(
        &StoreScope {
            installation: root.clone(),
            profile: root,
            database: path.canonicalize()?,
            generation: uuid::Uuid::new_v4().to_string(),
            space: "fixture".into(),
            owner: "routing".into(),
        },
        Some("fixture"),
    )?;
    store.meta_set(respire_app::metadata_gate::MODE_KEY, "controlled_writers")?;
    store.meta_set("memory_metadata_v1_enabled", "1")?;
    Ok(store)
}

pub fn record() -> Result<LocalRecord> {
    Ok(LocalRecord {
        id: "entry".into(),
        user: "routing".into(),
        updated_at: TIME.into(),
        deleted: false,
        payload: serde_json::from_value(payload())?,
    })
}

// Independent of the SQL mapper and wire serializer.
pub fn payload() -> Value {
    let revision = |digit: &str| format!("sha256:{}", digit.repeat(64));
    json!({
        "supersedes":"private386prior", "superseded_by":"private386next",
        "see_also":["private386linkA","private386linkB"], "kind":"reflection",
        "tags":"private386tagA,private386tagB", "title":"private386title",
        "content":format!("private386Head{}{}", "\u{754c}".repeat(512), TAIL),
        "user":"private386author", "computer":"private386computer", "project":"private386project",
        "created_at":"2024-01-01T01:01:01.001Z", "updated_at":"2024-02-02T02:02:02.002Z",
        "emotion":0.38671875, "parent_id":"private386parent", "importance":"trivial",
        "device":"private386device", "modified_by":"private386editor", "memory_contract":1,
        "summary":"private386summary", "source_refs":[{"id":"38600001-1234-4123-8123-123456789012","required":true,"revision":revision("a")}],
        "valid_until":"2030-03-03T03:03:03.003Z", "review_at":"2029-04-04T04:04:04.004Z",
        "artifact":{"path":"private386path","repo":"private386repo","commit":"private386commit","purpose":"private386purpose"},
        "verification":{
            "record_revision":revision("b"),"claim":"private386claim",
            "scope":{"project":"private386scopeProject","device":"private386scopeDevice","version":"private386version",
                     "from":"2023-05-05T05:05:05.005Z","until":"2031-06-06T06:06:06.006Z"},
            "evidence":[{"kind":"memory","id":"38600002-1234-4123-8123-123456789012","revision":revision("c")},
                        {"kind":"user","locator":"private386userLocator","revision":revision("d")},
                        {"kind":"primary","locator":"private386primaryLocator","revision":revision("e")},
                        {"kind":"run","locator":"private386runLocator","revision":revision("f")}],
            "method":"private386method","confirmed_by":{"kind":"trusted_host","id":"private386confirmer","event_id":"private386event"},
            "confirmed_at":"2024-07-07T07:07:07.007Z"
        }
    })
}

fn collect(value: &Value, markers: &mut Vec<String>) {
    match value {
        Value::Object(map) => map.values().for_each(|v| collect(v, markers)),
        Value::Array(items) => items.iter().for_each(|v| collect(v, markers)),
        Value::String(s) if s.len() >= 8 => markers.extend(s.split(',').map(String::from)),
        _ => (),
    }
}

pub fn clean(text: &str) -> bool {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let mut markers = vec![
        hex::encode([86; 32]),
        "V".repeat(32),
        STANDARD.encode([86; 32]),
        STANDARD.encode(AUTH),
        AUTH.into(),
        "private386".into(),
        TAIL.into(),
        "0.38671875".into(),
        "trivial".into(),
    ];
    collect(&payload(), &mut markers);
    for value in [
        "private386vector",
        "private386chunk",
        "private386artifact",
        TAIL,
    ] {
        markers.push(hex::encode(value));
        markers.push(STANDARD.encode(value));
        markers.push(serde_json::to_string(value.as_bytes()).unwrap());
    }
    // Contract and boolean values have no unique spelling outside their fields.
    markers.extend(["memory_contract", "required", "trusted_host"].map(String::from));
    !markers.iter().any(|s| text.contains(s))
}
