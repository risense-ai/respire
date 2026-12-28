//! Candidate selection and atomic merge use the existing application services.
use super::super::{
    reads,
    registration::{bind, RouteSpec, Verb},
    rest_dispatch::{self, LibraryContext},
    transport, Problem, V1Result,
};
use super::{memory_fields, memory_intent::WriteIntent, Create};
use super::memory_review_gate::{
    ct_eq, encode_review_token, hmac_sha256, library_key, memory_revision_token, sha256_hex,
    signing_hmac_key, ReviewToken,
};
use axum::{
    extract::{ConnectInfo, Request, State},
    http::StatusCode,
    response::Response,
    Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use respire_app::{memory::Kind, service, MemoryQuery};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::net::SocketAddr;

#[path = "memory_lifecycle.rs"]
mod memory_lifecycle;
#[cfg(test)]
#[path = "memory_merge.rs"]
mod memory_merge;

pub(super) fn routes() -> Router<SocketAddr> {
    let router = bind(
        Router::new(),
        RouteSpec::new(Verb::Post, "/v1/memories/candidates", "getMemoryCandidates"),
        candidates,
    );
    let router = bind(
        router,
        RouteSpec::new(Verb::Post, "/v1/memories/merge", "mergeMemories"),
        merge,
    );
    bind(
        router,
        RouteSpec::new(
            Verb::Post,
            "/v1/memories/{memoryId}/retitle",
            "retitleMemory",
        ),
        super::update,
    )
    .merge(memory_lifecycle::routes())
}

const MAX_CANDIDATES_LIMIT: usize = 100;

#[derive(Deserialize)]
struct Candidates {
    content: String,
    space_id: Option<String>,
    limit: Option<usize>,
    cursor: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct CandidatesCursor {
    v: u8,
    library_key: String,
    retrieval_revision: i64,
    offset: usize,
    content_hash: String,
    query_settings_hash: String,
    model: String,
    scoring_now: String,
}

fn canonical_json(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let mut sorted = Map::with_capacity(map.len());
            for key in keys {
                sorted.insert(key.clone(), canonical_json(&map[key]));
            }
            Value::Object(sorted)
        }
        Value::Array(items) => Value::Array(items.iter().map(canonical_json).collect()),
        other => other.clone(),
    }
}

fn canonical_query_settings_for_hash(value: &Value) -> Value {
    let mut normalized = canonical_json(value);
    if let Value::Object(ref mut map) = normalized {
        map.remove("now");
    }
    normalized
}

fn encode_candidates_cursor(cursor: &CandidatesCursor) -> V1Result<String> {
    let raw = serde_json::to_vec(cursor).map_err(|_| transport::unavailable())?;
    let payload = URL_SAFE_NO_PAD.encode(raw);
    let mac = hmac_sha256(signing_hmac_key(), payload.as_bytes());
    Ok(format!("{payload}.{}", URL_SAFE_NO_PAD.encode(mac)))
}

fn decode_candidates_cursor(raw: &str) -> V1Result<CandidatesCursor> {
    let (payload, sig_b64) = raw.split_once('.').ok_or_else(transport::invalid)?;
    if payload.is_empty() || sig_b64.is_empty() || sig_b64.contains('.') {
        return Err(transport::invalid());
    }
    let provided_mac = URL_SAFE_NO_PAD.decode(sig_b64).map_err(|_| transport::invalid())?;
    let expected_mac = hmac_sha256(signing_hmac_key(), payload.as_bytes());
    if !ct_eq(&provided_mac, &expected_mac) {
        return Err(transport::invalid());
    }
    let bytes = URL_SAFE_NO_PAD.decode(payload).map_err(|_| transport::invalid())?;
    let cursor: CandidatesCursor = serde_json::from_slice(&bytes).map_err(|_| transport::invalid())?;
    if cursor.v != 1
        || cursor.offset == 0
        || cursor.library_key.is_empty()
        || chrono::DateTime::parse_from_rfc3339(&cursor.scoring_now).is_err()
    {
        return Err(transport::invalid());
    }
    Ok(cursor)
}

pub(super) fn current_query_settings_hash(
    store: &respire_app::transport::local::LocalStore,
    content: &str,
) -> anyhow::Result<String> {
    let query = MemoryQuery::new(content).limit(service::DEFAULT_CANDIDATE_LIMIT);
    let query_settings = if respire_app::feedback::enabled()? {
        respire_app::feedback::query_settings_for_ids(store, &query, &store.active_nontrivial_ids()?)?
    } else {
        respire_app::feedback::query_settings_for_ids(store, &query, &[])?
    };
    let settings_bytes = serde_json::to_vec(&canonical_query_settings_for_hash(&query_settings))?;
    Ok(sha256_hex(&settings_bytes))
}

pub(super) struct CandidatePage {
    pub merge: Vec<service::ScoredEntry>,
    pub parent: Vec<service::ScoredEntry>,
    pub retrieval_revision: i64,
    pub query_settings_hash: String,
    pub model: String,
    pub limit: usize,
    pub truncated: bool,
    pub total_candidates: usize,
    pub next_cursor: Option<String>,
    pub review_token: Option<String>,
    pub review_session: Option<String>,
}

pub(super) fn classify_candidates_snapshot(
    store: &respire_app::transport::local::LocalStore,
    account: &str,
    content: &str,
    limit: usize,
    cursor: Option<&str>,
) -> V1Result<CandidatePage> {
    let decoded_cursor = cursor.map(decode_candidates_cursor).transpose()?;
    let library_key = library_key(store, account).map_err(super::write_failure)?;
    let service::CandidateSource { revision: retrieval_revision, eligible, snapshots } =
        service::CandidateSource::read(store).map_err(super::write_failure)?;
    let model = store.retrieval_model().map_err(super::write_failure)?;
    let query = MemoryQuery::new(content).limit(limit);
    let mut query_settings =
        respire_app::feedback::query_settings(store, &query, &eligible).map_err(super::write_failure)?;
    let content_hash = sha256_hex(content.as_bytes());
    let settings_bytes = serde_json::to_vec(&canonical_query_settings_for_hash(&query_settings))
        .map_err(|_| transport::unavailable())?;
    let query_settings_hash = sha256_hex(&settings_bytes);
    let (offset, scoring_now) = if let Some(cursor) = decoded_cursor {
        if cursor.content_hash != content_hash || cursor.library_key != library_key {
            return Err(transport::invalid());
        }
        if cursor.retrieval_revision != retrieval_revision
            || cursor.query_settings_hash != query_settings_hash
            || cursor.model != model
        {
            return Err(Problem::new(
                StatusCode::CONFLICT,
                "candidate_set_stale",
                "Candidate set changed since the cursor was issued; restart candidate lookup from the first page.",
            ));
        }
        if let Some(obj) = query_settings.as_object_mut() {
            obj.insert("now".to_owned(), Value::String(cursor.scoring_now.clone()));
        }
        (cursor.offset, cursor.scoring_now)
    } else {
        let now = query_settings
            .get("now")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| {
                chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
            });
        if let Some(obj) = query_settings.as_object_mut() {
            obj.insert("now".to_owned(), Value::String(now.clone()));
        }
        (0, now)
    };
    if eligible.is_empty() {
        if offset > 0 {
            return Err(transport::invalid());
        }
        return Ok(CandidatePage {
            merge: Vec::new(),
            parent: Vec::new(),
            retrieval_revision,
            query_settings_hash,
            model,
            limit,
            truncated: false,
            total_candidates: 0,
            next_cursor: None,
            review_token: None,
            review_session: None,
        });
    }
    service::require_candidates_ready(store, &eligible).map_err(super::write_failure)?;
    let report = respire_app::core_sdk::execute::<service::CandidateReport>(
        "candidate_report",
        json!({
            "model": model,
            "snapshots": snapshots,
            "content": content,
            "query_settings": query_settings,
            "limit": limit,
            "offset": offset,
        }),
    )
    .map_err(super::write_failure)?;
    if offset > 0 && offset >= report.total_candidates {
        return Err(transport::invalid());
    }
    let (review_token, review_session) = if !report.truncated {
        let entries: HashMap<_, _> = snapshots.iter().filter_map(|row| row.entry.as_ref())
            .map(|entry| (entry.id.as_str(), entry)).collect();
        let candidate = |id: &str| {
            let entry = entries.get(id).ok_or_else(transport::unavailable)?;
            let revision = memory_revision_token(entry).map_err(super::write_failure)?;
            Ok::<_, Problem>((id.to_owned(), revision))
        };
        let mut candidates: Vec<(String, String)> = Vec::new();
        if offset == 0 || report.total_candidates == 0 {
            for scored in report.merge.iter().chain(report.parent.iter()) {
                candidates.push(candidate(&scored.entry.id)?);
            }
        } else {
            let mut page_offset = 0usize;
            while page_offset < report.total_candidates {
                let chunk = respire_app::core_sdk::execute::<service::CandidateReport>(
                    "candidate_report",
                    json!({
                        "model": model,
                        "snapshots": snapshots,
                        "content": content,
                        "query_settings": query_settings,
                        "limit": MAX_CANDIDATES_LIMIT,
                        "offset": page_offset,
                    }),
                )
                .map_err(super::write_failure)?;
                for scored in chunk.merge.iter().chain(chunk.parent.iter()) {
                    candidates.push(candidate(&scored.entry.id)?);
                }
                match chunk.next_offset {
                    Some(next) if next > page_offset => page_offset = next,
                    _ => break,
                }
            }
        }
        let session = uuid::Uuid::new_v4().to_string();
        let token = encode_review_token(&ReviewToken {
            v: 1,
            nonce: session.clone(),
            library_key: library_key.clone(),
            snapshot_generation: retrieval_revision,
            query_settings_hash: query_settings_hash.clone(),
            model: model.clone(),
            content_hash: content_hash.clone(),
            candidates,
            complete: true,
        })?;
        (Some(token), Some(session))
    } else {
        (None, None)
    };
    let next_cursor = report
        .next_offset
        .map(|next| {
            encode_candidates_cursor(&CandidatesCursor {
                v: 1,
                library_key,
                retrieval_revision,
                offset: next,
                content_hash,
                query_settings_hash: query_settings_hash.clone(),
                model: model.clone(),
                scoring_now,
            })
        })
        .transpose()?;
    Ok(CandidatePage {
        merge: report.merge,
        parent: report.parent,
        retrieval_revision,
        query_settings_hash,
        model,
        limit: report.limit,
        truncated: report.truncated,
        total_candidates: report.total_candidates,
        next_cursor,
        review_token,
        review_session,
    })
}

async fn candidates(
    State(bound): State<SocketAddr>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    let scope = transport::authorize(&parts, peer, bound).await?;
    if parts.uri.query().is_some() {
        return Err(transport::invalid());
    }
    let input: Candidates = transport::json(body, super::super::super::MAX_BODY as usize).await?;
    if input.content.trim().is_empty() {
        return Err(transport::invalid());
    }
    let limit = input.limit.unwrap_or(service::DEFAULT_CANDIDATE_LIMIT);
    if limit == 0 || limit > MAX_CANDIDATES_LIMIT {
        return Err(transport::invalid());
    }
    let cursor = input.cursor;
    let account = scope.account.clone();
    let value = rest_dispatch::submit_recall(scope, move |ctx| {
        ctx.with_memory_store(input.space_id, |store, _| {
            let page = classify_candidates_snapshot(
                store,
                &account,
                &input.content,
                limit,
                cursor.as_deref(),
            )?;
            Ok(json!({
                "merge": page.merge,
                "parent": page.parent,
                "retrieval_revision": page.retrieval_revision,
                "limit": page.limit,
                "truncated": page.truncated,
                "total_candidates": page.total_candidates,
                "next_cursor": page.next_cursor,
                "review_token": page.review_token,
                "review_session": page.review_session,
            }))
        })
    })
    .await?;
    transport::json_response(StatusCode::OK, value)
}

#[derive(Deserialize, Serialize)]
struct Merge {
    ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_revisions: Option<HashMap<String, String>>,
    #[serde(flatten)]
    create: Create,
}

async fn merge(
    State(bound): State<SocketAddr>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    let scope = transport::authorize(&parts, peer, bound).await?;
    if parts.uri.query().is_some() {
        return Err(transport::invalid());
    }
    let dedup_gate = parts
        .headers
        .get("x-respire-dedup-gate")
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        == Some("1");
    let input: Merge = transport::json(body, super::super::super::MAX_BODY as usize).await?;
    if input.ids.is_empty() {
        return Err(transport::invalid());
    }
    if dedup_gate {
        let complete = input.source_revisions.as_ref().is_some_and(|revs| {
            input
                .ids
                .iter()
                .all(|id| revs.get(id).is_some_and(|rev| !rev.trim().is_empty()))
        });
        if !complete {
            return Err(Problem::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "revision_required",
                "Merge with X-Respire-Dedup-Gate: 1 requires source_revisions for every source ID.",
            ));
        }
    }
    super::validate_fields(Some(&input.create.content), &input.create.tags)?;
    let intent = WriteIntent::new(
        &input.create.intent,
        "merge",
        serde_json::to_value(&input).map_err(|_| transport::invalid())?,
    )?;
    let value = rest_dispatch::submit_memory_create(scope, move |ctx, admission| {
        let ids = input.ids;
        let source_revisions = input.source_revisions;
        let input = input.create;
        memory_fields::check_scope(
            ctx,
            input.space_id.clone(),
            input.intent.expected_scope.as_ref(),
        )?;
        reads::with_memory_store(ctx, input.space_id, |store, local| {
            if let Some(receipt) = intent.replay(store)? {
                return replay(ctx, admission, receipt);
            }
            // Resolve is an explicit endpoint; merge accepts exact IDs only.
            let revision = store.memory_revision().map_err(super::write_failure)?;
            let sources = ids
                .iter()
                .map(|id| {
                    let source = service::local_memory::read(store, id)
                        .map_err(super::write_failure)?.ok_or_else(super::missing_memory)?;
                    if let Some(expected) = &source_revisions {
                        let current = super::memory_review_gate::entry_record_revision(&source)
                            .map_err(super::write_failure)?;
                        if expected.get(id) != Some(&current) {
                            return Err(super::write_failure(respire_app::transport::local::MemorySourceChanged.into()));
                        }
                    }
                    Ok(source)
                })
                .collect::<V1Result<Vec<_>>>()?;
            if let Some(parent) = input.parent_id.as_deref().filter(|p| !p.is_empty()) {
                if store
                    .active_memory_exact(parent)
                    .map_err(super::write_failure)?
                    .is_none()
                {
                    return Err(super::missing_memory());
                }
            }
            let mut entry = super::new_entry(
                ctx.scope.account.clone(),
                input
                    .title
                    .unwrap_or_else(|| service::derive_title(&input.content)),
                input.content,
            );
            input.fields.inherit(&mut entry, &sources)?;
            entry.kind = match input.category.as_deref() {
                Some(kind) => Kind::try_from_str(kind).ok_or_else(transport::invalid)?,
                None => sources[0].kind,
            };
            entry.tags = input.tags;
            let patch = input.fields.metadata_patch()?;
            input.fields.apply(&mut entry)?;
            let mut item = service::merge_exact(
                store,
                &mut entry,
                &ids,
                &revision,
                input.parent_id.as_deref().unwrap_or_default(),
                false,
                patch.as_ref(),
                |entry, record_revision| {
                    memory_fields::validate_links(store, entry)?;
                    anyhow::ensure!(
                        super::admit_device_write(ctx, admission),
                        "memory commit was not admitted"
                    );
                    let item = memory_fields::item_with_revision(entry, record_revision);
                    intent.save(store, &item)?;
                    Ok(item)
                },
            )
            .map_err(super::write_failure)?;
            if !local {
                super::notify();
            }
            item["operation_id"] = json!(intent.id);
            Ok(item)
        })
    })
    .await?;
    transport::json_response(StatusCode::CREATED, value)
}

pub(super) fn replay(
    ctx: &LibraryContext<'_>,
    admission: &rest_dispatch::Admission,
    receipt: Value,
) -> V1Result<Value> {
    let item = replay_item(receipt)?;
    if !super::admit_device_write(ctx, admission) {
        return Err(transport::unavailable());
    }
    Ok(item)
}

fn replay_item(mut receipt: Value) -> V1Result<Value> {
    if receipt["purged"] == true {
        return Err(super::missing_memory());
    }
    let mut item = receipt
        .get_mut("item")
        .ok_or_else(transport::unavailable)?
        .take();
    if !item.is_object() {
        return Err(transport::unavailable());
    }
    item["operation_id"] = receipt["operation_id"].clone();
    Ok(item)
}

#[cfg(test)]
#[test]
fn purge_receipt_blocks_retry_after_restart() -> anyhow::Result<()> {
    use super::memory_intent::{public_receipt, receipt, Intent};
    use respire_app::transport::local::LocalStore;

    let dir = tempfile::tempdir()?;
    let path = dir.path().join("library.db");
    let store = crate::test_store::create(&path, "test")?;
    let entry = super::new_entry("writer".into(), "title".into(), "private".into());
    let item = memory_fields::item(&entry)?;
    let mut intent = Intent {
        operation_id: Some("original".into()),
        idempotency_key: Some("once".into()),
        expected_scope: None,
    };
    let request = WriteIntent::new(&intent, "create", item.clone())?;
    let revision = store.memory_revision()?;
    let saved = store.write_transaction(|| {
        memory_fields::commit(&store, &entry, false, &[], &revision, || true)?;
        request.save(&store, &item)
    })?;
    assert_eq!(replay_item(saved.clone())?["content"], "private");
    assert!(store.purge_memory_exact(&entry.id)?);
    drop(store);
    let store = LocalStore::open_read_only(&path)?;
    let status = receipt(&store, "original")?.unwrap();
    assert_eq!(public_receipt(status)?, public_receipt(saved)?);
    intent.operation_id = None;
    let by_key = WriteIntent::new(&intent, "create", item)?;
    for retry in [request, by_key] {
        let persisted = retry.replay(&store)?.unwrap();
        let error = replay_item(persisted).unwrap_err();
        assert_eq!(error.status(), StatusCode::NOT_FOUND);
    }
    let changed = WriteIntent::new(&intent, "create", json!({"content":"changed"}))?;
    let conflict = changed.replay(&store).unwrap_err();
    assert_eq!(conflict.status(), StatusCode::CONFLICT);
    assert!(store.read_record(&entry.id)?.is_none());
    Ok(())
}
