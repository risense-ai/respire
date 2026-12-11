//! Agent reads operate on the verified active library and preserve exact IDs.
use crate::runtime_http::v1::{
    reads,
    registration::{bind, RouteSpec, Verb},
    rest_dispatch::{self, Access, LibraryContext},
    transport::{self, invalid, unavailable},
    writes::{self, memory_intent},
    Problem, V1Result,
};
use axum::{
    extract::{ConnectInfo, Request, State},
    http::StatusCode,
    response::Response,
    Router,
};
use respire_app::{service, MemoryTransport};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashSet},
    net::SocketAddr,
};

#[derive(Clone, Copy)]
enum Read {
    Resolve,
    Receipt,
    Chain,
    Tree,
    Taxonomy,
    Prompt,
    AgentConfig,
    Due,
    Resort,
    Audit,
    Progress,
}

pub(super) fn routes() -> Router<SocketAddr> {
    let mut router = Router::new();
    for (path, id, read) in [
        ("/v1/memories/resolve", "resolveMemoryPrefix", Read::Resolve),
        (
            "/v1/memories/receipts/{operationId}",
            "getMemoryWriteReceipt",
            Read::Receipt,
        ),
        (
            "/v1/memories/{memoryId}/chain",
            "getMemoryChain",
            Read::Chain,
        ),
        ("/v1/tree", "getMemoryTree", Read::Tree),
        ("/v1/taxonomy", "getTaxonomy", Read::Taxonomy),
        ("/v1/prompt", "getAgentPrompt", Read::Prompt),
        ("/v1/agent-config", "getAgentConfig", Read::AgentConfig),
        ("/v1/reviews/due", "getDueReviews", Read::Due),
        (
            "/v1/organize/resort-status",
            "getResortStatus",
            Read::Resort,
        ),
        ("/v1/organize/audit", "getOrganizeAudit", Read::Audit),
        ("/v1/models/progress", "getModelProgress", Read::Progress),
    ] {
        router = bind(
            router,
            RouteSpec::new(Verb::Get, path, id),
            move |State(bound): State<SocketAddr>,
                  ConnectInfo(crate::network::Peer(peer)): ConnectInfo<crate::network::Peer>,
                  request: Request| handle(read, bound, peer, request),
        );
    }
    router
}

async fn handle(
    read: Read,
    bound: SocketAddr,
    peer: SocketAddr,
    request: Request,
) -> V1Result<Response> {
    let (parts, body) = request.into_parts();
    let scope = transport::authorize(&parts, peer, bound).await?;
    transport::json_optional::<Value>(body, 0).await?;
    let mut query = transport::query(parts.uri.query())?;
    let space = query.remove("space_id");
    let path = parts.uri.path().to_owned();
    let keys = if matches!(read, Read::Due) {
        Some(transport::session_keys(scope.clone()).await?)
    } else {
        None
    };
    let value = rest_dispatch::submit(scope, Access::Read, move |ctx| {
        let result = reads::with_memory_store(ctx, space, |store, _| {
            let value = match read {
                Read::Resolve => {
                    let prefix = query.remove("prefix").filter(|p| !p.is_empty()).ok_or_else(invalid)?;
                    let matches: Vec<_> = store.all(false).map_err(writes::write_failure)?.into_iter().filter(|row| row.id.starts_with(&prefix)).collect();
                    match matches.as_slice() {
                        [] => return Err(writes::missing_memory()),
                        [row] => json!({"id": row.id}),
                        _ => return Err(memory_intent::conflict("ambiguous_prefix", "Prefix matches multiple memories")),
                    }
                }
                Read::Receipt => {
                    let id = transport::decode(path.strip_prefix("/v1/memories/receipts/").ok_or_else(invalid)?, false)?;
                    let receipt = memory_intent::receipt(store, &id)?.ok_or_else(|| Problem::new(StatusCode::NOT_FOUND, "receipt_not_found", "Write receipt not found"))?;
                    memory_intent::public_receipt(receipt)?
                }
                Read::Chain => {
                    let id = path.strip_prefix("/v1/memories/").and_then(|p| p.strip_suffix("/chain")).ok_or_else(invalid)?;
                    let id = transport::decode(id, false)?;
                    let depth = number(&mut query, "depth", 3)?;
                    if !(1..=3).contains(&depth) { return Err(invalid()); }
                    chain(ctx, store, &id, depth)?
                }
                Read::Tree => {
                    let from = query.remove("from").unwrap_or_default();
                    let depth = number(&mut query, "depth", 3)?;
                    tree(&service::tree_scope_list(&store.all(false).map_err(writes::write_failure)?), &from, depth)?
                }
                Read::Taxonomy => json!({"categories": respire_app::taxonomy::CATALOG.iter().map(|c| json!({"title":c.title,"ai":c.ai,"gist":c.gist})).collect::<Vec<_>>()}),
                Read::Prompt => json!({"instructions":include_str!("../../../../../docs/i18n/respire.md")}),
                Read::AgentConfig => {
                    crate::engine::agent_config_read_result().map_err(writes::write_failure)?.summary
                }
                Read::Due => {
                    let keys = keys.as_ref().ok_or_else(unavailable)?;
                    let scope = respire_app::memory::model::Scope { project: query.remove("project"), ..Default::default() };
                    let now = query.remove("at").map(|value| writes::memory_fields::utc_timestamp(&value))
                        .transpose()?.unwrap_or_else(respire_app::review::now);
                    respire_app::review::ReviewService::new(keys, store, &ctx.scope.account).and_then(|review| review.due(&scope, &now)).map_err(writes::write_failure)?
                }
                Read::Resort => {
                    let (count, threshold) = service::counter_peek(&service::maintenance_path());
                    json!({"count":count,"threshold":threshold})
                }
                Read::Audit => audit(&store.all(false).map_err(writes::write_failure)?)?,
                Read::Progress => crate::model_progress::status().map_err(writes::write_failure)?,
            };
            Ok(value)
        })?;
        if !query.is_empty() { return Err(invalid()); }
        Ok(result)
    }).await?;
    transport::json_response(StatusCode::OK, value)
}

fn number(query: &mut BTreeMap<String, String>, key: &str, default: usize) -> V1Result<usize> {
    query
        .remove(key)
        .map(|value| value.parse().map_err(|_| invalid()))
        .unwrap_or(Ok(default))
}

fn chain(
    ctx: &LibraryContext<'_>,
    store: &respire_app::transport::local::LocalStore,
    id: &str,
    depth: usize,
) -> V1Result<Value> {
    let entry = ctx
        .library
        .memory_exact(store, id)
        .map_err(writes::write_failure)?
        .ok_or_else(writes::missing_memory)?;
    let mut ancestors = Vec::new();
    let mut cursor = entry.parent_id.clone();
    let mut visited = HashSet::from([id.to_owned()]);
    while !cursor.is_empty() {
        if !visited.insert(cursor.clone()) {
            return Err(memory_intent::conflict(
                "tree_cycle",
                "Memory ancestry contains a cycle",
            ));
        }
        let parent = ctx
            .library
            .memory_exact(store, &cursor)
            .map_err(writes::write_failure)?
            .ok_or_else(writes::missing_memory)?;
        cursor = parent.parent_id.clone();
        ancestors.push(writes::memory_fields::item(&parent)?);
    }
    ancestors.reverse();
    let mut descendants = Vec::new();
    let mut frontier = HashSet::from([entry.id.clone()]);
    let mut visited = HashSet::from([entry.id.clone()]);
    let rows = store.all(false).map_err(writes::write_failure)?;
    for _ in 0..depth {
        let mut next = HashSet::new();
        for row in rows
            .iter()
            .filter(|r| frontier.contains(&r.local_parent_id))
        {
            if !visited.insert(row.id.clone()) {
                return Err(memory_intent::conflict(
                    "tree_cycle",
                    "Memory descendants contain a cycle",
                ));
            }
            next.insert(row.id.clone());
            descendants.push(writes::memory_fields::item(
                &ctx.library
                    .open_memory(row)
                    .map_err(writes::write_failure)?,
            )?);
        }
        frontier = next;
    }
    Ok(
        json!({"ancestors":ancestors,"entry":writes::memory_fields::item(&entry)?,"descendants":descendants}),
    )
}

fn tree(rows: &[respire_app::StoredMemory], from: &str, depth: usize) -> V1Result<Value> {
    fn node(
        rows: &[respire_app::StoredMemory],
        id: &str,
        depth: usize,
        path: &mut HashSet<String>,
    ) -> V1Result<Value> {
        if !path.insert(id.to_owned()) {
            return Err(memory_intent::conflict(
                "tree_cycle",
                "Memory tree contains a cycle",
            ));
        }
        let row = rows
            .iter()
            .find(|r| r.id == id)
            .ok_or_else(writes::missing_memory)?;
        let mut children = Vec::new();
        if depth > 0 {
            for child in rows.iter().filter(|r| r.local_parent_id == id) {
                children.push(node(rows, &child.id, depth - 1, path)?);
            }
        }
        path.remove(id);
        Ok(json!({"id":row.id,"title":row.local_title,"kind":row.local_kind,"children":children}))
    }
    let roots = if from.is_empty() {
        rows.iter()
            .filter(|r| r.local_parent_id.is_empty())
            .map(|r| r.id.as_str())
            .collect()
    } else {
        vec![from]
    };
    let nodes = roots
        .into_iter()
        .map(|id| node(rows, id, depth, &mut HashSet::new()))
        .collect::<V1Result<Vec<_>>>()?;
    Ok(json!({"nodes":nodes}))
}

fn audit(rows: &[respire_app::StoredMemory]) -> V1Result<Value> {
    let mut orphans = Vec::new();
    let mut cycles = Vec::new();
    let mut invalid_importance = Vec::new();
    let mut by_title = BTreeMap::<&str, Vec<&str>>::new();
    let by_id: BTreeMap<_, _> = rows.iter().map(|r| (r.id.as_str(), r)).collect();
    for row in rows {
        if !row.local_parent_id.is_empty() && !by_id.contains_key(row.local_parent_id.as_str()) {
            orphans.push(&row.id);
        }
        if !matches!(
            row.local_importance.as_str(),
            "important" | "normal" | "trivial"
        ) {
            invalid_importance.push(&row.id);
        }
        if !row.local_title.trim().is_empty() {
            by_title
                .entry(row.local_title.trim())
                .or_default()
                .push(&row.id);
        }
        let mut visited = HashSet::new();
        let mut cursor = row.id.as_str();
        while let Some(current) = by_id.get(cursor) {
            if !visited.insert(cursor) {
                cycles.push(&row.id);
                break;
            }
            cursor = &current.local_parent_id;
        }
    }
    let duplicate_titles: Vec<_> = by_title
        .into_iter()
        .filter(|(_, ids)| ids.len() > 1)
        .map(|(title, ids)| json!({"title":title,"ids":ids}))
        .collect();
    Ok(
        json!({"orphans":orphans,"cycles":cycles,"invalid_importance":invalid_importance,"duplicate_titles":duplicate_titles}),
    )
}
