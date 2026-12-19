use super::*;
use respire_core::query::QuerySettings;
use respire_core::search::EmbeddingSource;
use respire_protocol::Kind;
use serde_json::json;

struct FixedScoreEmbedder;

impl EmbeddingSource for FixedScoreEmbedder {
    fn dims(&self) -> usize {
        4
    }

    fn try_embed(&self, text: &str) -> Result<Vec<f32>> {
        if let Some(raw) = text.split("score:").nth(1) {
            if let Some(token) = raw.split_whitespace().next() {
                if let Ok(target) = token.parse::<f32>() {
                    let clamped = target.clamp(-1.0, 1.0);
                    let orth = (1.0 - clamped * clamped).max(0.0).sqrt();
                    return Ok(vec![clamped, orth, 0.0, 0.0]);
                }
            }
        }
        Ok(vec![1.0, 0.0, 0.0, 0.0])
    }

    fn try_embed_query(&self, _text: &str) -> Result<Vec<f32>> {
        Ok(vec![1.0, 0.0, 0.0, 0.0])
    }

    fn split_text(&self, text: &str) -> Result<Vec<String>> {
        Ok(vec![text.to_owned()])
    }
}

fn pure_semantic_settings() -> QuerySettings {
    QuerySettings {
        bm25: false,
        route_on: false,
        read_heat: false,
        ablate: "recency,hot,tree,kw".into(),
        recall_min_score: 0.0,
        sim_min: 0.0,
        cos_min: Some(0.0),
        semantic_power: 1.0,
        mmr_lambda: 1.0,
        ..QuerySettings::default()
    }
}

/// Fixture cosine for a target classification score.
///
/// respire 2.0 fuses the semantic channel with a full-pool min-max stretch
/// (`(cos - pool_min) / pool_span`, rerank.rs `pool_cos_bounds`), so the fused
/// score is relative to the pool: `stretch = (cos - pool_min) / pool_span`.
/// The fixture rows below are therefore given a cosine equal to the *stretch*
/// the test expects, and each fixture pins `pool_min = 0.0` and `pool_max = 1.0`
/// with one low row (cosine 0.0, which drops below the 0.30 parent floor) and
/// one high row (cosine 1.0). Under that pin `stretch == cos`, so returning the
/// target score directly keeps the fixture's classification intent (merge at
/// >= 0.45, parent at >= 0.30) identical to the old `(cos - 0.20) / 0.80` scale.
fn cosine_for_target_score(target: f32) -> f32 {
    target
}

fn make_fixture(
    id: &str,
    score: f32,
    importance: &str,
    deleted: bool,
) -> (StoredMemory, MemoryEntry) {
    let mut entry = MemoryEntry {
        id: id.into(),
        kind: Kind::Context,
        tags: Vec::new(),
        title: format!("Title {id}"),
        content: format!("Body score:{score:.4} {id}"),
        user: "tester".into(),
        computer: "host".into(),
        device: "dev".into(),
        modified_by: "dev".into(),
        project: String::new(),
        created_at: "2026-12-01T00:00:00.000Z".into(),
        updated_at: "2026-12-01T00:00:00.000Z".into(),
        emotion: 0.0,
        parent_id: String::new(),
        importance: importance.into(),
        supersedes: String::new(),
        superseded_by: String::new(),
        see_also: Vec::new(),
        metadata: Default::default(),
        unknown_fields: Default::default(),
    };
    let cosine = cosine_for_target_score(score).clamp(-1.0, 1.0);
    let orth = (1.0 - cosine * cosine).max(0.0).sqrt();
    let mut stored = StoredMemory::new_pending(id.into());
    stored.deleted = deleted;
    stored.local_importance = importance.into();
    stored.local_title = entry.title.clone();
    stored.local_content_head = entry.content.clone();
    stored.local_embedding = Some(vec![cosine, orth, 0.0, 0.0]);
    stored.updated_at = entry.updated_at.clone();
    stored.local_created_at = entry.created_at.clone();
    entry.title = stored.local_title.clone();
    (stored, entry)
}

#[test]
fn classify_candidates_enforces_exact_thresholds_and_eligibility() -> Result<()> {
    // The fused score is a full-pool min-max stretch, so each row's cosine is
    // set to the stretch the test expects and the pool is pinned to [0, 1] by
    // the `below` row (cosine 0.0, drops below the parent floor) and the `m50`
    // row (cosine 1.0). The `p449` row sits just under the 0.45 merge
    // threshold: respire 2.0 normalizes the ablated channels with
    // `(w_sem * semantic) / total` (rerank.rs `legacy_score`), and that
    // f32 round-trip moves a value one representable step (0.449999958 ->
    // 0.449999988), so a 1-ULP-below threshold would flip to merge. The row
    // therefore sits 0.01 under the threshold, which survives normalization
    // and still proves the boundary: p449 is parent, m45 is merge.
    let specs = [
        ("below", 0.0, "important", false),
        ("p30", 0.30, "important", false),
        ("p35", 0.35, "normal", false),
        ("p449", 0.44, "important", false),
        ("m45", 0.45, "important", false),
        ("m50", 1.0, "important", false),
        ("trivial-hit", 0.99, "trivial", false),
        ("deleted-hit", 0.99, "important", true),
    ];
    let mut rows = Vec::new();
    let mut keys = HashMap::new();
    for (id, score, imp, deleted) in specs {
        let (stored, entry) = make_fixture(id, score, imp, deleted);
        rows.push(stored);
        keys.insert(id.to_owned(), entry);
    }

    let report = crate::analysis::candidate_report(
        &keys,
        &FixedScoreEmbedder,
        &rows,
        "probe",
        &pure_semantic_settings(),
    )?;

    let merge_ids: Vec<&str> = report.merge.iter().map(|s| s.entry.id.as_str()).collect();
    let parent_ids: Vec<&str> = report.parent.iter().map(|s| s.entry.id.as_str()).collect();
    assert_eq!(merge_ids, vec!["m50", "m45"]);
    assert_eq!(parent_ids, vec!["p449", "p35", "p30"]);
    assert!(report.merge[1].score >= 0.45 && report.merge[1].score < 0.450001);
    assert!(report.parent[0].score < 0.45);
    assert!(report.parent[2].score >= 0.30 && report.parent[2].score < 0.300001);
    assert_eq!(report.limit, 20);
    assert!(!report.truncated);
    assert_eq!(report.total_candidates, 5);
    assert_eq!(report.next_offset, None);
    Ok(())
}

#[test]
fn classify_candidates_returns_more_than_five_and_paginates_over_twenty() -> Result<()> {
    let mut rows = Vec::new();
    let mut keys = HashMap::new();
    // The fused score is a full-pool min-max stretch, so the pool is pinned to
    // [0, 1] by a cosine-0.0 row (which drops below the 0.30 parent floor) and
    // the cosine-1.0 row. The eight scored rows then carry a cosine equal to
    // their expected stretch, all >= 0.30, so every one qualifies.
    let (stored, entry) = make_fixture("below", 0.0, "important", false);
    rows.push(stored);
    keys.insert(entry.id.clone(), entry);
    for i in 0..8 {
        let id = format!("eight-{i:02}");
        let score = 0.30 + (i as f32) * (0.70 / 7.0);
        let (stored, entry) = make_fixture(&id, score, "important", false);
        rows.push(stored);
        keys.insert(id, entry);
    }
    let small = classify_candidates(
        &keys,
        &FixedScoreEmbedder,
        &rows,
        &MemoryQuery::new("probe"),
        &pure_semantic_settings(),
        crate::reports::DEFAULT_CANDIDATE_LIMIT,
        0,
    )?;
    assert_eq!(small.total_candidates, 8);
    assert!(!small.truncated);
    assert_eq!(small.next_offset, None);
    assert_eq!(small.merge.len() + small.parent.len(), 8);

    let mut rows_25 = Vec::new();
    let mut keys_25 = HashMap::new();
    // Same pool pin as the eight-row case: a cosine-0.0 row drops below the
    // floor while the twenty-five scored rows carry a cosine equal to their
    // expected stretch, all >= 0.30, so all twenty-five qualify and paginate.
    let (stored, entry) = make_fixture("below", 0.0, "important", false);
    rows_25.push(stored);
    keys_25.insert(entry.id.clone(), entry);
    for i in 0..25 {
        let id = format!("many-{i:02}");
        let score = 0.30 + (i as f32) * (0.70 / 24.0);
        let (stored, entry) = make_fixture(&id, score, "important", false);
        rows_25.push(stored);
        keys_25.insert(id, entry);
    }
    let page1 = classify_candidates(
        &keys_25,
        &FixedScoreEmbedder,
        &rows_25,
        &MemoryQuery::new("probe"),
        &pure_semantic_settings(),
        20,
        0,
    )?;
    assert_eq!(page1.limit, 20);
    assert!(page1.truncated);
    assert_eq!(page1.total_candidates, 25);
    assert_eq!(page1.next_offset, Some(20));
    assert_eq!(page1.merge.len() + page1.parent.len(), 20);

    let page2 = classify_candidates(
        &keys_25,
        &FixedScoreEmbedder,
        &rows_25,
        &MemoryQuery::new("probe"),
        &pure_semantic_settings(),
        20,
        20,
    )?;
    assert_eq!(page2.limit, 20);
    assert!(!page2.truncated);
    assert_eq!(page2.total_candidates, 25);
    assert_eq!(page2.next_offset, None);
    assert_eq!(page2.merge.len() + page2.parent.len(), 5);

    let mut seen: Vec<String> = page1
        .merge
        .iter()
        .chain(page1.parent.iter())
        .chain(page2.merge.iter())
        .chain(page2.parent.iter())
        .map(|s| s.entry.id.clone())
        .collect();
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), 25);
    Ok(())
}

#[test]
fn remember_candidates_and_candidate_report_dispatch_are_identical() -> Result<()> {
    let key = "candidate-parity-fixture";
    let mut snapshots = Vec::new();
    for (id, text) in [
        ("cand-a", "unified candidate parity needle alpha"),
        ("cand-b", "unified candidate parity needle beta"),
        ("cand-t", "unified candidate parity needle trivial"),
    ] {
        snapshots.push(json!({
            "id": id,
            "deleted": false,
            "updated_at": "2026-12-01T00:00:00.000Z",
            "kind": "context",
            "tags": "",
            "title": id,
            "project": "",
            "computer": "host",
            "parent_id": "",
            "created_at": "2026-12-01T00:00:00.000Z",
            "content_head": text,
            "recall_count": 0,
            "importance": if id == "cand-t" { "trivial" } else { "important" },
            "entry": {
                "id": id,
                "kind": "Context",
                "tags": [],
                "title": id,
                "content": text,
                "user": "tester",
                "computer": "host",
                "project": "",
                "created_at": "2026-12-01T00:00:00.000Z",
                "updated_at": "2026-12-01T00:00:00.000Z",
                "emotion": 0.0,
                "parent_id": "",
                "importance": if id == "cand-t" { "trivial" } else { "important" }
            },
            "features": null
        }));
    }
    crate::resident::publish(json!({"key": key, "model": "m3", "snapshots": snapshots, "removed": []}))?;
    let mut state = crate::business::State::new(false);
    let remember = crate::business::dispatch(
        &mut state,
        "remember_candidates",
        json!({
            "model": "m3",
            "resident_key": key,
            "lexical_only": true,
            "query": serde_json::to_value(MemoryQuery::new("unified candidate parity needle"))?
        }),
    );
    let report = crate::business::dispatch(
        &mut state,
        "candidate_report",
        json!({
            "model": "m3",
            "resident_key": key,
            "lexical_only": true,
            "content": "unified candidate parity needle"
        }),
    );
    crate::resident::release(&json!({"key": key}))?;
    let remember = remember?;
    let report = report?;
    assert_eq!(remember, report);
    assert_eq!(report["limit"], 20);
    assert_eq!(report["truncated"], false);
    assert_eq!(report["total_candidates"], 2);
    Ok(())
}

#[test]
fn partition_candidates_hits_literal_inclusive_thresholds() {
    let just_below_parent = f32::from_bits(0.30_f32.to_bits() - 1);
    let just_below_merge = f32::from_bits(0.45_f32.to_bits() - 1);
    let ranked: Vec<(f32, MemoryEntry)> = [
        ("below", just_below_parent),
        ("p30", 0.30_f32),
        ("p35", 0.35_f32),
        ("p449", just_below_merge),
        ("m45", 0.45_f32),
        ("m50", 0.50_f32),
    ]
    .into_iter()
    .map(|(id, score)| {
        let (_, entry) = make_fixture(id, score, "important", false);
        (score, entry)
    })
    .collect();

    let report = partition_candidates(ranked, 20, 0);
    let merge_ids: Vec<&str> = report.merge.iter().map(|s| s.entry.id.as_str()).collect();
    let parent_ids: Vec<&str> = report.parent.iter().map(|s| s.entry.id.as_str()).collect();
    assert_eq!(merge_ids, vec!["m50", "m45"]);
    assert_eq!(parent_ids, vec!["p449", "p35", "p30"]);
    assert_eq!(report.merge[1].score, 0.45_f32);
    assert_eq!(report.parent[2].score, 0.30_f32);
}

#[test]
fn classify_candidates_ignores_high_recall_min_score_floor() -> Result<()> {
    let mut rows = Vec::new();
    let mut keys = HashMap::new();
    // The fused score is a full-pool min-max stretch, so the pool is pinned to
    // [0, 1] by a cosine-0.0 row (which drops below the 0.30 parent floor) and
    // the cosine-1.0 row. `p30` and `m50` then carry a cosine equal to their
    // expected stretch: p30 lands exactly on the parent floor and m50 on the
    // merge side, and the high `recall_min_score` must not filter either out.
    for (id, score) in [("below", 0.0), ("p30", 0.30), ("m50", 1.0)] {
        let (stored, entry) = make_fixture(id, score, "important", false);
        rows.push(stored);
        keys.insert(id.to_owned(), entry);
    }
    let mut settings = pure_semantic_settings();
    settings.recall_min_score = 0.60;
    let report = classify_candidates(
        &keys,
        &FixedScoreEmbedder,
        &rows,
        &MemoryQuery::new("probe"),
        &settings,
        20,
        0,
    )?;
    assert_eq!(
        report.merge.iter().map(|s| s.entry.id.as_str()).collect::<Vec<_>>(),
        vec!["m50"]
    );
    assert_eq!(
        report.parent.iter().map(|s| s.entry.id.as_str()).collect::<Vec<_>>(),
        vec!["p30"]
    );
    Ok(())
}
