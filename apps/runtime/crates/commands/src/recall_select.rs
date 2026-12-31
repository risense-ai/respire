//! Local fast recall; historical mode arguments are ignored.
#[path = "recall_metadata.rs"]
mod metadata;
pub use metadata::{brief_layout, recall_metadata, require_metadata};
use anyhow::{Context, Result};
use respire_app::memory::model::{RenderBudget, RenderBudgetReceipt, RenderItem, RecallRepresentation};
use respire_app::memory::engine::RecalledWithContext;
use respire_app::transport::MemoryTransport;
use serde::Deserialize;
use serde_json::{json, Value};

#[cfg(test)]
#[path = "recall_select_tests.rs"]
mod tests;

#[derive(Deserialize)]
struct RecallResult {
    items: Vec<RecalledWithContext>,
    mode: String,
    warning: Option<String>,
    routing: respire_app::memory::model::RecallRouting,
    retrieval: Value,
    #[serde(default)]
    budget: Option<RenderBudgetReceipt>,
    #[serde(default)]
    filtered_by_score: Option<usize>,
    #[serde(default)]
    intent: Option<String>,
    #[serde(default)]
    procedure_pass: Option<usize>,
    #[serde(default)]
    procedure_promoted: Option<bool>,
}

/// Validate external layout input before opening a catalog or initializing a model.
pub fn decode_render_budget(encoded: Option<&str>, limit: usize, intent: &str) -> Result<Option<RenderBudget>> {
    use base64::Engine as _;
    encoded.map(|encoded| {
        let budget: RenderBudget = serde_json::from_slice(
            &base64::engine::general_purpose::STANDARD.decode(encoded)?)?;
        anyhow::ensure!(matches!(intent, "auto" | "fact" | "howto"), "unknown recall intent");
        anyhow::ensure!(budget.items.is_empty(),
            "CLI render budget items must be empty; titles come from the authorized catalog");
        anyhow::ensure!(budget.prefix_by_count.len() > limit,
            "render budget prefixes must cover zero through recall limit");
        Ok(budget)
    }).transpose()
}

pub fn require_render_budget(render_min_score: Option<f32>) -> Result<()> {
    anyhow::ensure!(render_min_score.is_none_or(f32::is_finite), "render minimum score must be finite");
    let capabilities: Value = respire_app::core_sdk::execute("capabilities", json!({}))?;
    anyhow::ensure!(capabilities["render_budget_contract"] == 1,
        "Core SDK does not support render budget contract 1; install a matching SDK");
    anyhow::ensure!(capabilities["howto_recall_contract"] == 1,
        "Core SDK does not support how-to recall contract 1; install a matching SDK");
    anyhow::ensure!(capabilities["superseded_status_contract"] == 1,
        "Core SDK does not support superseded status contract 1; install a matching SDK");
    if render_min_score.is_some() {
        anyhow::ensure!(capabilities["render_min_score_contract"] == 1,
            "Core SDK does not support render minimum score contract 1; install a matching SDK");
    }
    Ok(())
}

pub fn recall<E: respire_app::memory::search::Embedder>(
    keys: &respire_app::memory::SessionKeys,
    embedder: &E,
    candidates: &[respire_app::StoredMemory],
    source: Option<&respire_app::review::AuthorizedRecallSource>,
    query: &respire_app::MemoryQuery,
    store: &respire_app::transport::local::LocalStore,
    render_budget: Option<RenderBudget>,
    render_min_score: Option<f32>,
    intent: Option<&str>,
) -> Result<(Vec<RecalledWithContext>, String, Option<String>, respire_app::memory::model::RecallRouting, Value, Option<RenderBudgetReceipt>)> {
    recall_with_mode(keys, embedder, candidates, source, query, store, render_budget, render_min_score, intent, "fast")
}

pub fn recall_with_mode<E: respire_app::memory::search::Embedder>(
    keys: &respire_app::memory::SessionKeys,
    embedder: &E,
    candidates: &[respire_app::StoredMemory],
    source: Option<&respire_app::review::AuthorizedRecallSource>,
    query: &respire_app::MemoryQuery,
    store: &respire_app::transport::local::LocalStore,
    render_budget: Option<RenderBudget>,
    render_min_score: Option<f32>,
    intent: Option<&str>,
    _mode: &str,
) -> Result<(Vec<RecalledWithContext>, String, Option<String>, respire_app::memory::model::RecallRouting, Value, Option<RenderBudgetReceipt>)> {
    let mode = "fast";
    let decoded;
    let snapshots: Vec<_> = if store.is_plaintext() && !respire_app::core_sdk::resident_scope_active() {
        let source = source.context("missing authorized recall snapshot")?;
        let live = source.memories().iter().filter(|row| !row.deleted);
        anyhow::ensure!(live.map(|row| (&row.id, &row.user, row.deleted))
            .eq(candidates.iter().map(|row| (&row.id, &row.user, row.deleted))),
            respire_app::transport::local::MemorySourceChanged);
        source.snapshots().iter().filter(|snapshot| !snapshot.deleted).collect()
    } else {
        decoded = respire_app::memory::engine::snapshots(keys, candidates)?;
        decoded.iter().collect()
    };
    let superseded = if render_budget.is_some() {
        let metadata: respire_app::memory::model::RelatedResult = respire_app::core_sdk::execute("related_business", json!({
            "model": embedder.model_name(), "snapshots": snapshots,
            "query": query, "ids": [], "pairs": [],
            "related_settings": {"enabled": false}, "all_superseded": true,
        }))?;
        metadata.superseded
    } else { Default::default() };
    let render_budget = render_budget.map(|mut budget| -> Result<RenderBudget> {
        // Only encrypted resident catalogs need a second read to recover titles.
        let mut legacy;
        let records = if store.is_plaintext() { candidates } else {
            let authorized: std::collections::HashSet<_> = candidates.iter().map(|memory| &memory.id).collect();
            legacy = store.catalog_rows(false)?;
            legacy.retain(|memory| authorized.contains(&memory.id));
            &legacy
        };
        budget.items = records.iter().map(|memory| {
            let decoded;
            let title = if store.is_plaintext() { &memory.local_title } else {
                decoded = respire_app::MemoryEngine::open(keys, memory).context("decrypt title for render budget")?;
                &decoded.title
            };
            let title = if title.is_empty() { "(untitled)" } else { title };
            let state = if superseded.contains_key(&memory.id) { " \u{2192}superseded" } else { "" };
            Ok(RenderItem { id: memory.id.clone(), representation: RecallRepresentation::Title,
                rendered_text: format!("- {title}\u{ff08}{}\u{ff09}{state}", memory.id) })
        }).collect::<Result<Vec<_>>>()?;
        Ok(budget)
    }).transpose()?;
    let mut payload = json!({
        "model": embedder.model_name(), "snapshots": snapshots,
        "query": query, "mode": mode,
        "query_settings": respire_app::feedback::query_settings(store, query, candidates)?,
        "provider": null,
    });
    if let Some(budget) = &render_budget { payload["render_budget"] = json!(budget); }
    if let Some(min_score) = render_min_score { payload["render_min_score"] = json!(min_score); }
    if let Some(intent) = intent {
        let ids: Vec<String> = candidates.iter().map(|memory| memory.id.clone()).collect();
        let runs: std::collections::HashMap<String, Value> = store.skill_run_stats(&ids)?.into_iter()
            .map(|(id, stats)| (id, json!({"ok": stats.ok, "fail": stats.fail}))).collect();
        payload["intent"] = json!(intent);
        payload["skill_runs"] = json!(runs);
    }
    let mut result: RecallResult = respire_app::core_sdk::execute(
        "query_business",
        payload,
    )?;
    if render_min_score.is_some() {
        let filtered = result.filtered_by_score.context("Core omitted required render score receipt")?;
        result.retrieval["filtered_by_score"] = json!(filtered);
    }
    if intent.is_some() {
        let resolved = result.intent.as_deref().context("Core omitted required intent receipt")?;
        anyhow::ensure!(matches!(resolved, "typed" | "howto" | "fact"), "invalid Core intent receipt");
        result.retrieval["intent"] = json!(resolved);
        result.retrieval["procedure_pass"] = json!(result.procedure_pass.context("Core omitted procedure count")?);
        result.retrieval["procedure_promoted"] = json!(result.procedure_promoted.context("Core omitted procedure promotion receipt")?);
    }
    if render_budget.is_some() { result.retrieval["superseded"] = json!(superseded); }
    if let Some(request) = &render_budget {
        let receipt = result.budget.as_ref().context("Core omitted required render budget receipt")?;
        let body = receipt.items.iter().map(|item| item.rendered_text.as_str()).collect::<Vec<_>>().join(&request.separator);
        let text = if receipt.status == respire_app::memory::model::RenderBudgetStatus::WrapperOverBudget {
            anyhow::ensure!(receipt.items.is_empty(), "Core returned items with an over-budget wrapper");
            String::new()
        } else {
            format!("{}{}{}", request.prefix_by_count.get(receipt.items.len()).context("invalid budget item count")?, body, request.suffix)
        };
        anyhow::ensure!(receipt.rendered_text == text && receipt.chars == text.chars().count()
            && receipt.chars <= request.budget_chars && receipt.budget_chars == request.budget_chars
            && receipt.selected_count == receipt.items.len()
            && receipt.tokens.is_none() && receipt.tokenizer_id.is_none() && receipt.estimated
            && receipt.items.iter().all(|item| request.items.iter().any(|source|
                source.id == item.id && source.representation == item.representation && source.rendered_text == item.rendered_text))
            && result.items.iter().map(|item| item.entry.id.as_str()).eq(receipt.items.iter().map(|item| item.id.as_str())),
            "Core render budget contract mismatch; dynamic block refused");
    }
    if respire_app::env::var("RSRS_DEBUG_SCORE").is_ok_and(|value| value == "1") {
        eprintln!("{}", serde_json::to_string(&result.retrieval)?);
    }
    Ok((result.items, result.mode, result.warning, result.routing, result.retrieval, result.budget))
}
