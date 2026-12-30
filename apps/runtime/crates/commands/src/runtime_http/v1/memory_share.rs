//! Additive /v1/memories/share subtree export endpoint.
use super::{
    reads,
    registration::{bind, RouteSpec, Verb},
    rest_dispatch::{self, Access},
    transport::{self, invalid},
    writes::{self, memory_intent, write_failure},
    Problem, V1Result,
};
use axum::{
    extract::{ConnectInfo, Request, State},
    http::{header::CONTENT_TYPE, HeaderMap, StatusCode},
    response::Response,
    Router,
};
use respire_app::{
    input_error::InputError,
    service::{self, ShareImportConflict},
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::net::SocketAddr;

const SHARE_IMPORT_LIMIT: usize = 4 * 1024 * 1024;

pub(super) fn routes(bound: SocketAddr) -> Router {
    let base = bind(
        Router::new(),
        RouteSpec::new(Verb::Get, "/v1/memories/share", "shareMemorySubtree"),
        get,
    );
    let preview = bind(
        base,
        RouteSpec::new(Verb::Post, "/v1/memories/share/preview", "previewMemoryShareImport"),
        preview_import,
    );
    bind(
        preview,
        RouteSpec::new(Verb::Post, "/v1/memories/share/import", "importMemoryShare"),
        apply_import,
    )
    .with_state(bound)
}

fn non_null<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreviewImportRequest {
    payload: String,
    #[serde(default, deserialize_with = "non_null")]
    title: Option<String>,
    #[serde(default, deserialize_with = "non_null")]
    space_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ImportRequest {
    payload: String,
    #[serde(default, deserialize_with = "non_null")]
    parent: Option<String>,
    #[serde(default, deserialize_with = "non_null")]
    title: Option<String>,
    #[serde(default, deserialize_with = "non_null")]
    force: Option<bool>,
    #[serde(default, deserialize_with = "non_null")]
    space_id: Option<String>,
}

fn require_json_media_type(headers: &HeaderMap) -> V1Result<()> {
    let ok = headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(';').next().unwrap_or("").trim().eq_ignore_ascii_case("application/json"))
        .unwrap_or(false);
    if !ok {
        return Err(Problem::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported_media_type",
            "Content-Type must be application/json",
        ));
    }
    Ok(())
}

fn decode_share_payload(raw: &str, title: Option<&str>) -> V1Result<respire_app::share::SharePayload> {
    if raw.trim().is_empty() {
        return Err(invalid());
    }
    let mut payload = respire_app::share::decode(raw).map_err(|_| invalid())?;
    if let Some(t) = title.map(str::trim).filter(|s| !s.is_empty()) {
        payload.root_title = t.to_owned();
    }
    Ok(payload)
}

fn share_error(err: anyhow::Error) -> Problem {
    if err.is::<ShareImportConflict>() {
        return memory_intent::conflict(
            "share_import_conflict",
            "Import blocked by same-topic existing memories",
        );
    }
    if err.is::<respire_app::share::InvalidSharePayload>() {
        return invalid();
    }
    if err.is::<service::IndexPending>() {
        return memory_intent::conflict("index_pending", "Index is still building for candidate scoring");
    }
    if let Some(input) = err.downcast_ref::<InputError>() {
        if input.0.starts_with("prefix is not unique") {
            return memory_intent::conflict("ambiguous_prefix", "Prefix matches multiple memories");
        }
        return writes::missing_memory();
    }
    write_failure(err)
}

async fn get(
    State(bound): State<SocketAddr>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    let scope = transport::authorize(&parts, peer, bound).await?;
    transport::json_optional::<Value>(body, 0).await?;
    let mut query = transport::query(parts.uri.query())?;
    let space = query.remove("space_id");
    let root = query
        .remove("root")
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .ok_or_else(invalid)?;
    if !query.is_empty() {
        return Err(invalid());
    }
    let value = rest_dispatch::submit(scope, Access::Read, move |ctx| {
        reads::with_memory_store(ctx, space, |store, _| {
            let (payload, encoded) = service::export_subtree_payload_from_store(store, &root)
                .map_err(share_error)?;
            let prompt = respire_app::share::build_prompt(&payload, &encoded);
            Ok(json!({
                "root": payload.root_title,
                "count": payload.items.len(),
                "chars": payload.total_chars(),
                "prompt_chars": prompt.chars().count(),
                "prompt": prompt,
                "payload": encoded,
            }))
        })
    })
    .await?;
    transport::json_response(StatusCode::OK, value)
}

async fn preview_import(
    State(bound): State<SocketAddr>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    let scope = transport::authorize(&parts, peer, bound).await?;
    if parts.uri.query().is_some() {
        return Err(invalid());
    }
    require_json_media_type(&parts.headers)?;
    let req: PreviewImportRequest = transport::json(body, SHARE_IMPORT_LIMIT).await?;
    let payload = decode_share_payload(&req.payload, req.title.as_deref())?;
    let value = rest_dispatch::submit(scope, Access::Read, move |ctx| {
        reads::with_memory_store(ctx, req.space_id, |store, _| {
            let selection = store.active_selection().map_err(|_| transport::unavailable())?;
            respire_app::core_sdk::profiles::scoped(selection, || {
                let model = store.retrieval_model()?;
                service::share_candidates_from_store(store, &payload, &model)
            })
            .map_err(share_error)
        })
    })
    .await?;
    transport::json_response(StatusCode::OK, value)
}

async fn apply_import(
    State(bound): State<SocketAddr>,
    ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
    request: Request,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    let scope = transport::authorize(&parts, peer, bound).await?;
    if parts.uri.query().is_some() {
        return Err(invalid());
    }
    require_json_media_type(&parts.headers)?;
    let req: ImportRequest = transport::json(body, SHARE_IMPORT_LIMIT).await?;
    let payload = decode_share_payload(&req.payload, req.title.as_deref())?;
    let parent = req.parent.unwrap_or_default();
    let force = req.force.unwrap_or(false);
    let space = req.space_id;
    let value = rest_dispatch::submit_publication(
        scope,
        move |ctx, admission| {
            reads::with_memory_store(ctx, space, |store, device_local| {
                let selection = store.active_selection().map_err(|_| transport::unavailable())?;
                respire_app::core_sdk::profiles::scoped(selection, || {
                    let model = store.retrieval_model()?;
                    let report = service::import_share_payload_into_store::<respire_app::memory::bge::BgeEmbedder>(
                        store,
                        &ctx.scope.account,
                        &payload,
                        &parent,
                        force,
                        &model,
                        None,
                        || ctx.may_commit() && admission.admit(),
                    )?;
                    if !device_local && report.imported > 0 {
                        writes::notify();
                    }
                    Ok(json!({
                        "root_title": payload.root_title,
                        "imported": report.imported,
                        "skipped": report.skipped,
                        "reattached": report.reattached,
                        "orphaned": report.orphaned,
                        "parent": parent,
                    }))
                })
                .map_err(share_error)
            })
        },
        || Problem::new(
            StatusCode::CONFLICT,
            "share_import_outcome_unknown",
            "Check memories before retrying",
        ),
        true,
    )
    .await?;
    transport::json_response(StatusCode::OK, value)
}

#[cfg(test)]
mod tests {
    use super::{decode_share_payload, require_json_media_type, share_error};
    use axum::{
        http::{header::CONTENT_TYPE, HeaderMap, HeaderValue, StatusCode},
        response::IntoResponse,
    };
    use respire_app::{
        core_sdk::search::HashingEmbedder,
        memory::search::Embedder,
        service::{self, ShareImportConflict},
        transport::local::LocalStore,
        Kind, MemoryEntry, MemoryTransport,
    };

    #[test]
    fn media_type_and_payload_validation() {
        let mut h = HeaderMap::new();
        assert_eq!(require_json_media_type(&h).unwrap_err().into_response().status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
        h.insert(CONTENT_TYPE, HeaderValue::from_static("Application/JSON; charset=utf-8"));
        assert!(require_json_media_type(&h).is_ok());
        assert_eq!(decode_share_payload("  ", None).unwrap_err().into_response().status(), StatusCode::BAD_REQUEST);
        assert_eq!(decode_share_payload("not-json", None).unwrap_err().into_response().status(), StatusCode::BAD_REQUEST);
        assert!(serde_json::from_str::<super::PreviewImportRequest>(r#"{"payload":"x","title":null}"#).is_err());
        assert!(serde_json::from_str::<super::ImportRequest>(r#"{"payload":"x","force":null}"#).is_err());
        assert!(serde_json::from_str::<super::ImportRequest>(r#"{"payload":"x"}"#).is_ok());
    }

    #[test]
    fn preview_and_import_share_payload_enforce_conflicts_and_admission() -> anyhow::Result<()> {
        let _guard = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir()?;
        let store = LocalStore::open_plaintext(&dir.path().join("share.db"))?;
        let embedder = HashingEmbedder::new(8);
        let existing = MemoryEntry {
            metadata: Default::default(), unknown_fields: Default::default(),
            id: "existing-root".into(), kind: Kind::Context, tags: vec![],
            title: "Shared Topic".into(), content: "Existing body".into(),
            user: "owner".into(), computer: "c".into(), project: "p".into(),
            created_at: "2026-10-27T09:00:00Z".into(), updated_at: "2026-10-27T09:00:00Z".into(),
            emotion: 0.0, parent_id: String::new(), importance: "normal".into(),
            device: "d".into(), modified_by: "d".into(),
            supersedes: String::new(), superseded_by: String::new(), see_also: vec![],
        };
        let artifact = embedder.prepare(&existing)?.artifact;
        store.put_entry(&existing, "owner", &existing.updated_at, false, None, &artifact)?;
        let (_, encoded) = service::export_subtree_payload_from_store(&store, "existing-root")?;
        let payload = decode_share_payload(&encoded, Some("Custom Root"))?;

        let preview = service::share_candidates_from_store(&store, &payload, embedder.model_name())?;
        assert_eq!(preview["root_title"], "Custom Root");
        assert_eq!(preview["count"], 1);

        let missing = service::import_share_payload_into_store::<HashingEmbedder>(
            &store, "owner", &payload, "missing-id", false, embedder.model_name(), None, || true,
        ).unwrap_err();
        assert_eq!(share_error(missing).into_response().status(), StatusCode::NOT_FOUND);

        let cancelled = service::import_share_payload_into_store::<HashingEmbedder>(
            &store, "owner", &payload, "existing-root", false, embedder.model_name(), None, || false,
        );
        assert!(cancelled.is_err());

        let report = service::import_share_payload_into_store::<HashingEmbedder>(
            &store, "owner", &payload, "existing-root", false, embedder.model_name(), None, || true,
        )?;
        assert_eq!(report.imported, 1);
        let _defer = respire_app::core_sdk::defer_indexing();
        let report = service::import_share_payload_into_store(
            &store, "owner", &payload, "existing-root", true, embedder.model_name(), Some(&embedder), || true,
        )?;
        assert_eq!(report.imported, 1);
        for row in store.entry_records(false)?.iter().filter(|row| row.entry.id != "existing-root") {
            assert!(row.memory.local_artifact.is_empty());
        }

        let err = share_error(anyhow::Error::new(ShareImportConflict("dup".into())));
        assert_eq!(err.into_response().status(), StatusCode::CONFLICT);
        let before = service::export_subtree_payload_from_store(&store, &existing.id)?.0;
        let mut unrelated = existing.clone();
        unrelated.id = "unrelated-invalid-body".into();
        store.put_entry(&unrelated, "owner", &unrelated.updated_at, false, None, &artifact)?;
        let db = rusqlite::Connection::open(dir.path().join("share.db"))?;
        respire_app::transport::local::register_witness_functions(&db)?;
        db.execute("UPDATE memories SET extras='{' WHERE id=?1", [&unrelated.id])?;
        assert!(store.active_entry_records([unrelated.id.as_str()]).is_err());
        assert!(service::export_json_from_store(&store).is_err());
        let isolated = service::export_subtree_payload_from_store(&store, &existing.id)?.0;
        assert_eq!(serde_json::to_value(&isolated.items)?, serde_json::to_value(&before.items)?);
        assert_eq!(isolated.items[0].id, existing.id);
        let selected = &isolated.items[1].id;
        db.execute("UPDATE memories SET extras='{' WHERE id=?1", [selected])?;
        let readable = service::export_subtree_payload_from_store(&store, &existing.id)?.0;
        assert!(readable.items.iter().all(|item| &item.id != selected));
        assert_eq!(readable.items.len() + 1, isolated.items.len());
        db.execute("UPDATE memories SET extras='{' WHERE id=?1", [&existing.id])?;
        let bad_root = service::export_subtree_payload_from_store(&store, &existing.id)?.0;
        assert_eq!(bad_root.root_title, before.root_title);
        assert_eq!(bad_root.items.len() + 1, readable.items.len());
        Ok(())
    }
}
