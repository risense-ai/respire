use super::{
    reads::with_memory_store,
    registration::{bind, RouteSpec, Verb},
    rest_dispatch,
    transport::{self, invalid},
    writes::{admit_device_write, memory_fields, new_entry, notify, write_failure},
    V1Result,
};
use axum::{
    extract::{ConnectInfo, Request, State},
    http::StatusCode,
    response::Response,
    Router,
};
use chrono::{Local, NaiveDate, SecondsFormat, TimeZone};
use respire_app::{service, transport::local::LocalStore, MemoryEntry};
use serde::Deserialize;
use serde_json::{json, Value};
use std::net::SocketAddr;

#[path = "diary_fragments.rs"]
mod fragments;

pub(super) fn routes(bound: SocketAddr) -> Router {
    bind(
        fragments::routes(),
        RouteSpec::new(Verb::Post, "/v1/diary", "upsertDiaryEntry"),
        upsert,
    )
    .with_state(bound)
}

pub(super) fn parse_date(raw: &str) -> V1Result<NaiveDate> {
    NaiveDate::parse_from_str(raw, "%Y-%m-%d")
        .ok()
        .filter(|day| day.format("%Y-%m-%d").to_string() == raw)
        .ok_or_else(invalid)
}

pub(super) fn item(entry: MemoryEntry) -> Value {
    json!({
        "id": entry.id, "date": crate::util::local_day_of(&entry.created_at),
        "content": entry.content, "updated_at": entry.updated_at,
    })
}

#[derive(Deserialize)]
struct Upsert {
    space_id: Option<String>,
    date: String,
    content: String,
}

async fn upsert(
    State(bound): State<SocketAddr>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    let scope = transport::authorize(&parts, peer, bound).await?;
    if parts.uri.query().is_some() {
        return Err(invalid());
    }
    let input = transport::json::<Upsert>(body, super::super::MAX_BODY as usize).await?;
    if input.content.trim().is_empty() {
        return Err(invalid());
    }
    let day = parse_date(&input.date)?;
    let created = Local
        .from_local_datetime(&day.and_hms_opt(12, 0, 0).ok_or_else(invalid)?)
        .single()
        .ok_or_else(invalid)?
        .to_utc()
        .to_rfc3339_opts(SecondsFormat::Millis, true);
    let entry = rest_dispatch::submit_memory_write(scope, move |ctx, admission| {
        with_memory_store(ctx, input.space_id, |store, device_local| {
            let entry = append(
                &ctx.scope.account,
                store,
                &input.date,
                input.content,
                created,
                || !device_local || admit_device_write(ctx, admission),
            )
            .map_err(write_failure)?;
            if !device_local {
                notify();
            }
            Ok(entry)
        })
    })
    .await?;
    transport::json_response(StatusCode::OK, item(entry))
}

use crate::engine::memory_write::read_tracks;
#[cfg(test)]
use respire_app::service::local_memory;

fn append(
    account: &str,
    store: &LocalStore,
    date: &str,
    content: String,
    created: String,
    admit: impl FnOnce() -> bool,
) -> anyhow::Result<MemoryEntry> {
    let user = crate::util::current_user();
    let (id, title) = crate::engine::diary_track_identity(&user, date);
    let revision = store.memory_revision()?;
    let rows = store.active_diary_tracks(&id, &title)?;
    let mut tracks = read_tracks(store, &rows, &id, &title, &user, account)?.into_iter();
    let primary = tracks.next();
    let previous = primary.is_some();
    let entry = if let Some(mut entry) = primary {
        let marker = format!("{}\n", crate::engine::diary_track_marker(date));
        let mut merged = String::new();
        for previous in std::iter::once(&entry).chain(tracks.as_slice()) {
            let body = previous
                .content
                .strip_prefix(&marker)
                .unwrap_or(&previous.content);
            merged.push_str(body);
            if !body.is_empty() && !body.ends_with('\n') {
                merged.push('\n');
            }
        }
        merged.push_str(&content);
        entry.content = merged;
        entry.updated_at = store.edit_stamp(&entry.id)?;
        entry.modified_by = service::device_tag();
        entry
    } else {
        let mut entry = new_entry(account.to_owned(), title, content);
        entry.id = id;
        entry.created_at = created;
        entry.importance = "trivial".to_owned();
        entry
    };
    let duplicates: Vec<_> = tracks.map(|track| track.id).collect();
    store.write_transaction(|| {
        memory_fields::commit(store, &entry, previous, &duplicates, &revision, admit)
    })?;
    Ok(entry)
}

#[cfg(test)]
#[test]
fn diary_append_preserves_structured_body_and_legacy_evidence() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("memories.db");
    let date = "2026-12-17";
    let created = "2026-12-17T12:00:00.000Z";
    let store = LocalStore::create_preview(&path)?;
    let root = dir.path().canonicalize()?;
    let scope = respire_app::transport::local::StoreScope {
        installation: root.clone(),
        profile: root,
        database: path.canonicalize()?,
        generation: uuid::Uuid::new_v4().to_string(),
        space: "fixture".into(),
        owner: "alice".into(),
    };
    store.install_store_scope(&scope, None)?;
    let body = "long entry ".repeat(60);
    let first = append("alice", &store, date, body.clone(), created.into(), || true)?;
    // Simulate retained evidence on a converted row without requiring a Vault.
    rusqlite::Connection::open(&path)?.execute(
        "UPDATE memories SET ciphertext='legacy',nonce='nonce' WHERE id=?1",
        [&first.id],
    )?;
    drop(store);

    let store = LocalStore::open_preview(&path)?;
    assert!(append(
        "alice",
        &store,
        date,
        "denied".into(),
        created.into(),
        || false
    )
    .is_err());
    let next = append(
        "alice",
        &store,
        date,
        "after restart".into(),
        created.into(),
        || true,
    )?;
    assert_eq!(next.id, first.id);
    drop(store);
    let store = LocalStore::open_preview(&path)?;
    let saved = local_memory::read(&store, &first.id)?.expect("daily track");
    assert_eq!(saved.content, format!("{body}\nafter restart"));
    let hits = respire_app::diary::search(&store, None, "after restart", 5, 4000, false)?;
    let hit = hits.items.first().expect("converted diary hit");
    assert_eq!(hit.source_id, first.id);
    let fragment = respire_app::diary::read_fragment(
        &store, None, &first.id, &hit.fragment_id, 0, 4000,
    )?;
    assert!(fragment.items[0].text.contains("after restart"));
    let evidence: (String, String) = rusqlite::Connection::open(&path)?.query_row(
        "SELECT ciphertext,nonce FROM memories WHERE id=?1",
        [&first.id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    assert_eq!(evidence, ("legacy".into(), "nonce".into()));
    Ok(())
}
