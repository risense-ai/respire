use super::*;
use crate::i18n::fixtures::search as text;

#[test]
fn model_identity_and_calibration_stay_internal_to_the_request() -> anyhow::Result<()> {
    struct NamedEmbedder;
    impl Embedder for NamedEmbedder {
        fn model_id(&self) -> Option<&str> {
            Some("granite-311m-r2")
        }
        fn dims(&self) -> usize {
            2
        }
        fn embed(&self, _text: &str) -> Vec<f32> {
            vec![1.0, 0.0]
        }
    }
    let embedder: Box<dyn Embedder> = Box::new(NamedEmbedder);
    assert_eq!(Embedder::model_id(&embedder), Some("granite-311m-r2"));
    assert_eq!(
        EmbeddingSource::model_id(&embedder),
        Some("granite-311m-r2")
    );
    let default_wire = serde_json::to_value(crate::query::QuerySettings::default())?;
    let override_settings = crate::query::QuerySettings::default().with_model_calibration("m3");
    assert_eq!(serde_json::to_value(&override_settings)?, default_wire);
    let roundtrip: crate::query::QuerySettings = serde_json::from_value(default_wire)?;
    assert_eq!(roundtrip.resolved_calibration.get(), None);
    let keys = std::collections::HashMap::<String, crate::MemoryEntry>::new();
    let rows = Vec::<StoredMemory>::new();
    let query = crate::MemoryQuery::new("probe");
    for scored in [false, true] {
        for settings in [
            crate::query::QuerySettings::default(),
            override_settings.clone(),
        ] {
            let expected = settings
                .resolved_calibration
                .get()
                .unwrap_or_else(|| ModelCalibration::for_model(Some("granite-311m-r2")));
            if scored {
                crate::query::MemoryEngine::recall_local_scored(
                    &keys, &embedder, &rows, &query, &settings,
                )?;
            } else {
                crate::query::MemoryEngine::recall_local(
                    &keys, &embedder, &rows, &query, &settings,
                )?;
            }
            assert_eq!(settings.resolved_calibration.get(), Some(expected));
        }
    }
    Ok(())
}

#[test]
fn kw_ablation_with_normalize_ablation_false_does_not_leak_lexical_score() {
    let mut hit = StoredMemory::new_pending("hit".into());
    hit.local_title = "storage transaction rollback".into();
    hit.local_embedding = Some(vec![0.70, (1.0_f32 - 0.70_f32.powi(2)).sqrt()]);
    let mut miss = hit.clone();
    miss.id = "miss".into();
    miss.local_title = "garden planting season".into();
    let rows = [&hit, &miss];
    let lexical = crate::rank::LexicalIndex::build(&rows).scores("storage transaction rollback");
    assert!(lexical[0] > lexical[1]);
    for max_fusion in [false, true] {
        let settings = crate::query::QuerySettings {
            ablate: "kw,recency,hot,tree".into(),
            normalize_ablation: false,
            route_on: false,
            sim_min: 0.0,
            debug_score: true,
            max_fusion,
            ..Default::default()
        };
        let ranked = rerank_semantic_with_settings(
            &rows,
            &[1.0, 0.0],
            "storage transaction rollback",
            &Default::default(),
            &settings,
        );
        assert_eq!(ranked.len(), 2);
        assert_eq!(
            ranked[0].1, ranked[1].1,
            "ablation must remove lexical evidence"
        );
        for row in &settings.diagnostics.borrow().scores {
            assert_eq!(row["kw"], 0.0);
        }
    }
}

#[test]
fn tiered_recall_keeps_lexical_scale_consistent_across_importance_tiers() -> anyhow::Result<()> {
    struct FixedEmbedder;
    impl Embedder for FixedEmbedder {
        fn dims(&self) -> usize {
            2
        }
        fn embed(&self, _text: &str) -> Vec<f32> {
            vec![1.0, 0.0]
        }
    }
    let titles = [
        ("important-hit", "important", "storage graph"),
        ("normal-hit", "normal", "storage graph"),
        ("normal-noise", "normal", "garden planting"),
        ("trivial-hit", "trivial", "storage graph"),
    ];
    let mut rows = Vec::new();
    let mut keys = std::collections::HashMap::new();
    for (id, importance, title) in titles {
        let entry: crate::MemoryEntry = serde_json::from_value(serde_json::json!({
            "id": id, "kind": "Context", "tags": [], "title": title, "content": title,
            "user": "test", "computer": "test", "project": "", "parent_id": "",
            "created_at": "2026-12-01T00:00:00.000Z",
            "updated_at": "2026-12-01T00:00:00.000Z", "emotion": -1.0,
            "importance": importance,
        }))?;
        let mut row = StoredMemory::new_pending(id.into());
        row.local_embedding = Some(vec![0.10, (1.0_f32 - 0.10_f32.powi(2)).sqrt()]);
        row.local_title = title.into();
        row.local_content_head = title.into();
        row.local_importance = importance.into();
        keys.insert(id.to_owned(), entry);
        rows.push(row);
    }
    let refs: Vec<_> = rows.iter().collect();
    let query = "storage graph rollback isolation";
    let expected = crate::rank::LexicalIndex::build(&refs).scores(query);
    assert!(expected[0] > 0.0 && expected[0] < 1.0);
    let settings = crate::query::QuerySettings {
        route_on: false,
        ablate: "recency,hot,tree".into(),
        sim_min: 0.0,
        recall_min_score: 0.0,
        mmr_lambda: 1.0,
        debug_score: true,
        ..Default::default()
    };
    let hits = crate::query::MemoryEngine::recall_local_scored(
        &keys,
        &FixedEmbedder,
        &rows,
        &crate::MemoryQuery::new(query).limit(10),
        &settings,
    )?;
    assert_eq!(
        settings.diagnostics.borrow().tiers,
        ["important", "normal", "trivial"]
    );
    let diagnostics = settings.diagnostics.borrow();
    for (index, row) in rows.iter().enumerate() {
        let score = diagnostics
            .scores
            .iter()
            .find(|score| score["id"] == row.id)
            .unwrap();
        let kw = score["kw"].as_f64().unwrap() as f32;
        assert!(
            (kw - expected[index]).abs() < 1e-6,
            "{} lost absolute BM25 coverage",
            row.id
        );
    }
    let score_for = |id| hits.iter().find(|(_, entry)| entry.id == id).unwrap().0;
    assert!((score_for("important-hit") - score_for("normal-hit")).abs() < 1e-6);
    assert!((score_for("important-hit") - score_for("trivial-hit")).abs() < 1e-6);
    Ok(())
}

#[test]
fn attention_head_distribution_is_a_probability_over_candidates() {
    let p = head_distribution(&[0.1, 0.9, 0.5], 1.0);
    let total: f32 = p.iter().sum();
    assert!((total - 1.0).abs() < 1e-5);
    let peak = p.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    assert_eq!(peak, p[1]);
    assert!(p[1] > p[2] && p[2] > p[0]);
    assert!(head_distribution(&[], 1.0).is_empty());
    let uniform = head_distribution(&[0.5, 0.5], 0.7);
    assert!((uniform[0] - 0.5).abs() < 1e-6 && (uniform[1] - 0.5).abs() < 1e-6);
}

#[test]
fn auto_gate_switches_to_attention_only_for_small_pools() {
    assert!(auto_attention_gate(49, "what happened"));
    assert!(auto_attention_gate(300, text::KEYWORD));
    // Fitted logistic flips between 376 and 377 authorized entries.
    assert!(auto_attention_gate(375, "q"));
    assert!(!auto_attention_gate(377, "q"));
    assert!(!auto_attention_gate(4_766, text::KEYWORD));
    assert!(!auto_attention_gate(4_853, text::KEYWORD));
}

#[test]
fn query_settings_reject_unknown_fusion_modes_and_bad_temperature() {
    let mut settings = crate::query::QuerySettings::default();
    assert!(settings.validate().is_ok());
    settings.fusion = "softmax".into();
    assert!(settings.validate().is_err());
    settings.fusion = "auto".into();
    settings.fusion_temperature = 0.0;
    assert!(settings.validate().is_err());
}

#[test]
fn exact_phrase_requires_latin_boundaries_but_preserves_cjk() {
    assert!(exact_phrase_matches("learn rust today", "rust"));
    assert!(!exact_phrase_matches("trust", "rust"));
    assert!(!exact_phrase_matches(
        "resident regression keywords",
        "resident regression keyword"
    ));
    assert!(exact_phrase_matches(
        "resident regression keyword.",
        "resident regression keyword"
    ));
    assert!(exact_phrase_matches(text::INDEX_STATE, text::INDEX_PHRASE));
    assert!(!exact_phrase_matches("anything", ""));
    assert!(!exact_phrase_matches("drives", "i"));
    assert_eq!(
        keyword_score(
            &["i".into()],
            &Default::default(),
            "context",
            "",
            "Drives",
            ""
        ),
        0.0
    );
}

#[test]
fn hashing_embedder_produces_normalized() {
    let e = HashingEmbedder::default();
    let v = e.embed(text::CHINESE_SENTENCE);
    assert_eq!(v.len(), 256);
    let norm: f32 = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    assert!((norm - 1.0).abs() < 1e-5);
    let boxed: Box<dyn Embedder> = Box::new(HashingEmbedder::new(8));
    assert_eq!(Embedder::dims(&boxed), 8);
    assert_eq!(boxed.embed("ab").len(), 8);
    assert_eq!(boxed.embed_query("ab").len(), 8);
}

#[test]
fn reused_centered_scorer_preserves_legacy_bits() {
    let mean = [1.0, 0.0];
    let left = [0.0, 1.0];
    // Golden bits from the original pairwise scorer. A vector equal to the
    // mean has no centered direction, so two such vectors use raw cosine.
    let expected = [0x3f35_04f4, 0, 0x3f80_0000, 0];
    let centered = centered_cosine_from(&left, &mean);
    let uncentered = centered_cosine_from(&mean, &mean);
    let actual = [
        centered(&[-1.0, 0.0]),
        centered(&mean),
        uncentered(&mean),
        uncentered(&left),
    ];
    assert_eq!(actual.map(f32::to_bits), expected);
}

#[test]
fn mean_vector_and_centered_cosine() {
    assert!(mean_vector(&[]).is_none());
    let a = [1.0f32, 0.0];
    let b = [0.0f32, 1.0];
    match mean_vector(&[&a, &b]) {
        Some(mu) => {
            assert!((mu[0] - 0.5).abs() < 1e-6);
            assert!((mu[1] - 0.5).abs() < 1e-6);
            let c = centered_cosine(&a, &a, &mu);
            assert!(c > 0.9);
        }
        None => panic!("mean vector of two non-empty slices must exist"),
    }
}

#[test]
fn similar_texts_have_higher_cosine() {
    let e = HashingEmbedder::default();
    let a = e.embed(text::RUST_MEMORY_SYSTEMS);
    let b = e.embed(text::RUST_MEMORY_PARALLEL);
    let c = e.embed(text::PYTHON_ML_FULL);
    let sim_ab = cosine_similarity(&a, &b);
    let sim_ac = cosine_similarity(&a, &c);
    assert!(
        sim_ab > sim_ac,
        "similar texts should have higher cosine: {sim_ab} vs {sim_ac}"
    );
}

#[test]
fn empty_embedding_returns_zero_cosine() {
    assert!((cosine_similarity(&[], &[1.0])).abs() < 1e-6);
    assert_eq!(document_text("same text", "same text"), "same text");
    assert_eq!(document_text("title", "body"), "title\nbody");
    assert_eq!(document_text("", "body"), "body");
    let v = vec![0.0; 256];
    let u = vec![1.0; 256];
    assert!((cosine_similarity(&v, &u)).abs() < 1e-6);
}

fn feedback_rows() -> Vec<StoredMemory> {
    ["one", "two"]
        .into_iter()
        .map(|id| {
            let mut row = StoredMemory::new_pending(id.into());
            row.local_title = "Rust".into();
            row.local_embedding = Some(vec![1.0, 0.0]);
            row
        })
        .collect()
}
#[test]
fn feedback_disabled_preserves_legacy_scores_and_enabled_replaces_read_heat() {
    let mut rows = feedback_rows();
    rows[0].local_recall_count = 15;
    let refs: Vec<_> = rows.iter().collect();
    let tree = Default::default();
    let baseline = crate::query::QuerySettings::default();
    let old = rerank_semantic_with_settings(&refs, &[1.0, 0.0], "Rust", &tree, &baseline);
    let mut disabled = baseline.clone();
    let mut ignored = crate::query::FeedbackSettings::default();
    ignored.good.insert("two".into(), 15);
    ignored.bad.insert("one".into(), 5);
    disabled.feedback = Some(ignored);
    assert_eq!(
        old,
        rerank_semantic_with_settings(&refs, &[1.0, 0.0], "Rust", &tree, &disabled)
    );
    assert_eq!(old[0].0, 0);
    let mut enabled = baseline;
    let mut feedback = crate::query::FeedbackSettings::default();
    feedback.enabled = true;
    feedback.good.insert("two".into(), 1);
    enabled.feedback = Some(feedback);
    let actual = rerank_semantic_with_settings(&refs, &[1.0, 0.0], "Rust", &tree, &enabled);
    assert_eq!(actual[0].0, 1);
}
/// P0-2 acceptance: with feedback=None a recall_count of 1000 must not move
/// any score once read heat is off (the default); read_heat=true must still
/// move it, so the equality is a real gate rather than a vacuous one.
#[test]
fn feedback_none_recall_count_1000_does_not_change_scores() {
    let build = |recall: i64| {
        let mut rows = feedback_rows();
        rows[0].local_recall_count = recall;
        rows
    };
    let cold = build(0);
    let hot = build(1000);
    let cold_refs: Vec<_> = cold.iter().collect();
    let hot_refs: Vec<_> = hot.iter().collect();
    let tree = Default::default();
    let settings = crate::query::QuerySettings::default();
    assert!(!settings.read_heat, "read heat must default off (P0-2)");
    assert_eq!(
        rerank_semantic_with_settings(&cold_refs, &[1.0, 0.0], "Rust", &tree, &settings),
        rerank_semantic_with_settings(&hot_refs, &[1.0, 0.0], "Rust", &tree, &settings),
        "feedback=None + recall_count=1000 must not change scores"
    );
    let on = crate::query::QuerySettings {
        read_heat: true,
        ..crate::query::QuerySettings::default()
    };
    assert_ne!(
        rerank_semantic_with_settings(&cold_refs, &[1.0, 0.0], "Rust", &tree, &on),
        rerank_semantic_with_settings(&hot_refs, &[1.0, 0.0], "Rust", &tree, &on),
        "read_heat=true must still apply recall_count heat (gate stays real)"
    );
}
#[test]
fn feedback_uses_original_good_heat_and_bad_penalty_saturation() {
    assert_eq!(hit_score(0), 0.0);
    assert_eq!(hit_score(1), 0.25);
    assert_eq!(hit_score(15), 1.0);
    assert_eq!(hit_score(100), 1.0);
    let rows = feedback_rows();
    let refs: Vec<_> = rows.iter().collect();
    let tree = Default::default();
    let mut settings = crate::query::QuerySettings::default();
    let mut feedback = crate::query::FeedbackSettings::default();
    feedback.enabled = true;
    settings.feedback = Some(feedback.clone());
    let neutral = rerank_semantic_with_settings(&refs, &[1.0, 0.0], "Rust", &tree, &settings);
    for count in [1, 5, 500] {
        feedback.bad.insert("one".into(), count);
        settings.feedback = Some(feedback.clone());
        let actual = rerank_semantic_with_settings(&refs, &[1.0, 0.0], "Rust", &tree, &settings);
        let score = actual
            .iter()
            .find(|(id, _)| *id == 0)
            .map(|(_, score)| *score);
        let base = neutral
            .iter()
            .find(|(id, _)| *id == 0)
            .map(|(_, score)| *score);
        if let (Some(score), Some(base)) = (score, base) {
            assert!((score - base * (1.0 - 0.4 * count.min(5) as f32 / 5.0)).abs() < 1e-6);
        } else {
            panic!("fixture unexpectedly crossed candidate floor");
        }
    }
    feedback.bad_penalty = false;
    settings.feedback = Some(feedback);
    assert_eq!(
        neutral,
        rerank_semantic_with_settings(&refs, &[1.0, 0.0], "Rust", &tree, &settings)
    );
}
#[test]
fn feedback_protocol_defaults_and_numeric_fields_are_strict() -> anyhow::Result<()> {
    let legacy: crate::query::QuerySettings =
        serde_json::from_value(serde_json::json!({"route_on":true}))?;
    assert!(legacy.feedback.is_none());
    let enabled: crate::query::FeedbackSettings =
        serde_json::from_value(serde_json::json!({"enabled":true}))?;
    assert!(enabled.bad_penalty);
    assert!(enabled.good.is_empty() && enabled.bad.is_empty());
    for invalid in [
        serde_json::json!({"enabled":"false"}),
        serde_json::json!({"enabled":true,"good":{"id":-1}}),
        serde_json::json!({"enabled":true,"bad":{"id":"1"}}),
        serde_json::json!({"enabled":true,"unknown":1}),
    ] {
        assert!(serde_json::from_value::<crate::query::FeedbackSettings>(invalid).is_err());
    }
    Ok(())
}

#[test]
fn feedback_contexts_do_not_leak_between_concurrent_requests() -> anyhow::Result<()> {
    let rows = std::sync::Arc::new(feedback_rows());
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(4));
    let mut threads = Vec::new();
    for target in 0..4 {
        let rows = rows.clone();
        let barrier = barrier.clone();
        threads.push(std::thread::spawn(move || {
            let id = target % 2;
            let mut feedback = crate::query::FeedbackSettings::default();
            feedback.enabled = true;
            feedback
                .good
                .insert(if id == 0 { "one" } else { "two" }.into(), 15);
            let mut settings = crate::query::QuerySettings::default();
            settings.feedback = Some(feedback);
            let refs: Vec<_> = rows.iter().collect();
            barrier.wait();
            for _ in 0..25 {
                assert_eq!(
                    rerank_semantic_with_settings(
                        &refs,
                        &[1.0, 0.0],
                        "Rust",
                        &Default::default(),
                        &settings
                    )[0]
                    .0,
                    id
                );
            }
        }));
    }
    for thread in threads {
        thread
            .join()
            .map_err(|_| anyhow::anyhow!("request isolation test panicked"))?;
    }
    Ok(())
}

#[test]
fn rerank_semantic_filters_by_threshold() {
    let mut entries = vec![
        StoredMemory::new_pending("1".into()),
        StoredMemory::new_pending("2".into()),
    ];
    let e = HashingEmbedder::default();
    entries[0].local_embedding = Some(e.embed(text::RUST_MEMORY_PROGRAMMING));
    entries[0].local_title = text::RUST_BEGINNER.into();
    entries[0].local_kind = "context".into();
    entries[0].local_tags = "rust".into();
    entries[1].local_embedding = Some(e.embed(text::PYTHON_ML));
    entries[1].local_title = text::PYTHON_TUTORIAL.into();
    entries[1].local_kind = "context".into();
    entries[1].local_tags = "python".into();
    let query_vec = e.embed(text::RUST_MEMORY_QUERY);
    let refs: Vec<&StoredMemory> = entries.iter().collect();
    let tree = std::collections::HashMap::new();
    let ranked = rerank_semantic(&refs, &query_vec, text::RUST_MEMORY_QUERY, &tree);
    assert!(!ranked.is_empty());
    assert_eq!(ranked[0].0, 0); // first after sort is index 0 (Rust)
    let mut semantic_hit = StoredMemory::new_pending("semantic".into());
    semantic_hit.local_embedding = Some(vec![0.45, (1.0f32 - 0.45f32.powi(2)).sqrt()]);
    let mut lexical_noise = StoredMemory::new_pending("noise".into());
    lexical_noise.local_embedding = Some(vec![0.10, (1.0f32 - 0.10f32.powi(2)).sqrt()]);
    lexical_noise.local_title = "unrelated phrase".into();
    lexical_noise.local_recall_count = 1000;
    let rows = [&semantic_hit, &lexical_noise];
    // Absolute lexical coverage can outweigh weak semantic evidence without
    // a hard cosine gate. Keyword ablation must remove that compensation.
    let settings = crate::query::QuerySettings::default();
    let found = rerank_semantic_with_settings(
        &rows,
        &[1.0, 0.0],
        "unrelated phrase",
        &Default::default(),
        &settings,
    );
    assert_eq!(
        found.iter().map(|row| row.0).collect::<Vec<_>>(),
        vec![1, 0]
    );
    assert_eq!(settings.diagnostics.borrow().dropped_by_cos, 0);
    // With the lexical channel ablated the noise row loses its compensation and
    // falls below the default sim_min floor, so only the semantic hit survives.
    let mut ablated = crate::query::QuerySettings::default();
    ablated.ablate = "kw,recency,hot,tree".into();
    let ablated_found = rerank_semantic_with_settings(
        &rows,
        &[1.0, 0.0],
        "unrelated phrase",
        &Default::default(),
        &ablated,
    );
    assert_eq!(
        ablated_found.iter().map(|row| row.0).collect::<Vec<_>>(),
        vec![0]
    );
}

/// Tree-position axis: a root (depth 0) and an active subtree should beat a same-semantics deep leaf.
#[test]
fn rerank_semantic_tree_axis_lifts_roots() {
    let e = HashingEmbedder::default();
    let mut root = StoredMemory::new_pending("root".into());
    root.local_title = text::NOTEBOOK_TITLE.into();
    root.local_kind = "context".into();
    root.local_embedding = Some(e.embed(text::NOTEBOOK_QUERY));
    let mut leaf = StoredMemory::new_pending("leaf".into());
    leaf.local_title = text::OLD_NOTEBOOK_TITLE.into();
    leaf.local_kind = "context".into();
    leaf.local_parent_id = "root".into();
    leaf.local_embedding = Some(e.embed(text::NOTEBOOK_QUERY));
    // Leaf has no subtree activity, depth 2+; root subtree activity comes from the leaf updated_at — the leaf old stamp is already empty (0),
    // root depth 0 gets +0.04; at equal semantics the root should lead.
    let list = vec![leaf, root];
    let refs: Vec<&StoredMemory> = list.iter().collect();
    let tree = crate::engine::build_tree_meta(&refs);
    let qv = e.embed(text::NOTEBOOK_QUERY);
    let ranked = rerank_semantic(&refs, &qv, text::NOTEBOOK_QUERY, &tree);
    assert_eq!(ranked[0].0, 1, "root (depth 0) should rank before the leaf");
}

#[test]
fn rerank_locally_fallback() {
    let entries = vec![
        (
            "context".into(),
            "".into(),
            text::UNRELATED.into(),
            text::UNRELATED_BODY.into(),
        ),
        (
            "context".into(),
            "".into(),
            "Rust".into(),
            text::NO_QUERY_WORD.into(),
        ),
        (
            "context".into(),
            "".into(),
            text::UNRELATED.into(),
            text::RUST_ONE_MENTION.into(),
        ),
    ];
    let ranked = rerank_locally(&entries, "rust");
    assert_eq!(ranked[0], 1);
}

#[test]
fn high_baseline_768d_granite_distribution_separates_target_and_filters_noise() {
    fn vec768_with_cos(cos: f32) -> Vec<f32> {
        let mut v = vec![0.0f32; 768];
        v[0] = cos;
        v[1] = (1.0 - cos * cos).max(0.0).sqrt();
        v
    }
    let query_vec = vec768_with_cos(1.0);
    let now = chrono::Utc::now();
    let recent = now.to_rfc3339();
    let older = (now - chrono::Duration::days(60)).to_rfc3339();
    let make_row = |id: &str, cos: f32, parent_id: &str, created: &str, title: &str| {
        let mut row = StoredMemory::new_pending(id.into());
        row.local_embedding = Some(vec768_with_cos(cos));
        row.local_parent_id = parent_id.into();
        row.local_created_at = created.into();
        row.updated_at = created.into();
        row.local_title = title.into();
        row
    };
    let rows = vec![
        make_row("root-a", 0.72, "", &recent, "Category A"),
        make_row("root-b", 0.75, "", &recent, "Category B"),
        make_row("noise-1", 0.74, "root-a", &recent, "Unrelated recent 1"),
        make_row("noise-2", 0.78, "root-a", &recent, "Unrelated recent 2"),
        make_row("noise-3", 0.82, "root-b", &recent, "Unrelated recent 3"),
        make_row("target", 0.90, "root-b", &older, "Target older leaf"),
    ];
    let refs: Vec<&StoredMemory> = rows.iter().collect();
    let tree = crate::engine::build_tree_meta(&refs);
    let settings = crate::query::QuerySettings::default().with_model_calibration("granite-311m-r2");
    let ranked = rerank_semantic_with_settings_at(
        &refs,
        &query_vec,
        "query without exact lexical match",
        &tree,
        &settings,
        now,
    );
    // The 0.40/median cos gate is gone (respire 3.0 has no cosine gate); the
    // narrow granite band is separated by the active model calibration.
    assert_eq!(
        settings.diagnostics.borrow().cos_gate,
        0.0,
        "default path must not apply an absolute or median cosine gate"
    );
    assert_eq!(
        settings.diagnostics.borrow().dropped_by_cos,
        0,
        "no default cosine gate means no rows dropped by cosine"
    );
    assert_eq!(
        ranked[0].0, 5,
        "older leaf target (cos=0.90) must rank first over recent roots and noise"
    );
    let noise3 = ranked
        .iter()
        .find(|(idx, _)| *idx == 4)
        .map(|(_, s)| *s)
        .unwrap_or(0.0);
    assert!(
        ranked[0].1 > noise3 + 0.15,
        "target score {} must clearly separate from cos=0.82 noise {}",
        ranked[0].1,
        noise3
    );
}

#[test]
fn tiered_recall_reuses_full_pool_bounds_on_768d_high_baseline() -> anyhow::Result<()> {
    struct Fixed768Embedder;
    impl Embedder for Fixed768Embedder {
        fn model_id(&self) -> Option<&str> {
            Some("granite-311m-r2")
        }
        fn dims(&self) -> usize {
            768
        }
        fn embed(&self, _text: &str) -> Vec<f32> {
            let mut v = vec![0.0f32; 768];
            v[0] = 1.0;
            v
        }
    }
    fn vec768_with_cos(cos: f32) -> Vec<f32> {
        let mut v = vec![0.0f32; 768];
        v[0] = cos;
        v[1] = (1.0 - cos * cos).max(0.0).sqrt();
        v
    }
    let now = chrono::Utc::now();
    let recent = now.to_rfc3339();
    let older = (now - chrono::Duration::days(60)).to_rfc3339();
    let make_row = |id: &str,
                    cos: f32,
                    imp: &str,
                    created: &str,
                    title: &str|
     -> anyhow::Result<(StoredMemory, crate::MemoryEntry)> {
        let mut row = StoredMemory::new_pending(id.into());
        row.local_embedding = Some(vec768_with_cos(cos));
        row.local_importance = imp.into();
        row.local_created_at = created.into();
        row.updated_at = created.into();
        row.local_title = title.into();
        let entry: crate::MemoryEntry = serde_json::from_value(serde_json::json!({
            "id": id,
            "kind": "Context",
            "tags": [],
            "title": title,
            "content": title,
            "user": "test",
            "computer": "test",
            "project": "",
            "created_at": created,
            "updated_at": created,
            "emotion": -1.0,
            "parent_id": "",
            "importance": imp
        }))?;
        Ok((row, entry))
    };
    let pairs = vec![
        make_row(
            "imp-noise",
            0.80,
            "important",
            &recent,
            "Important recent noise",
        )?,
        make_row("norm-target", 0.90, "normal", &older, "Normal older target")?,
        make_row("norm-noise-1", 0.72, "normal", &recent, "Normal noise 1")?,
        make_row("norm-noise-2", 0.75, "normal", &recent, "Normal noise 2")?,
    ];
    let rows: Vec<StoredMemory> = pairs.iter().map(|(r, _)| r.clone()).collect();
    let keys: std::collections::HashMap<String, crate::MemoryEntry> =
        pairs.into_iter().map(|(_, e)| (e.id.clone(), e)).collect();
    let mut settings = crate::query::QuerySettings::default();
    settings.now = Some(now);
    let query = crate::MemoryQuery::new("unrelated query").limit(5);
    let hits = crate::query::MemoryEngine::recall_local_scored(
        &keys,
        &Fixed768Embedder,
        &rows,
        &query,
        &settings,
    )?;
    assert!(!hits.is_empty());
    assert_eq!(
        settings.diagnostics.borrow().tiers,
        vec!["important", "normal"]
    );
    assert_eq!(hits[0].1.id, "norm-target");
    let bounds = settings
        .resolved_cos_bounds
        .get()
        .ok_or_else(|| anyhow::anyhow!("full-pool bounds cached"))?;
    // Bounds cover the whole authorized pool (0.72-0.90), never the admitted
    // subset an old absolute/median gate would have narrowed them to.
    assert!((bounds.0 - 0.72).abs() < 1e-6 && (bounds.1 - 0.90).abs() < 1e-6);
    assert_eq!(
        settings.diagnostics.borrow().dropped_by_cos,
        0,
        "no default cosine gate means no rows dropped by cosine"
    );
    Ok(())
}

#[test]
fn no_model_empty_embeddings_degrades_cleanly_to_bm25() {
    let mut hit = StoredMemory::new_pending("hit".into());
    hit.local_title = "Order cue limit 500".into();
    let mut noise = StoredMemory::new_pending("noise".into());
    noise.local_title = "Frontend build timeout".into();
    let rows = [&noise, &hit];
    let query = "cue alpha";
    let mut legacy_only = crate::query::QuerySettings::default();
    legacy_only.bm25 = false;
    assert!(
        rerank_semantic_with_settings(&rows, &[], query, &Default::default(), &legacy_only)
            .is_empty(),
        "legacy exact_pending / legacy_kw alone must not admit single-term multi-word query"
    );
    let settings = crate::query::QuerySettings::default();
    let ranked = rerank_semantic_with_settings(&rows, &[], query, &Default::default(), &settings);
    assert_eq!(ranked.len(), 1);
    assert_eq!(ranked[0].0, 1);
    let mut zero_floor = crate::query::QuerySettings::default();
    zero_floor.sim_min = 0.0;
    let ranked_zero =
        rerank_semantic_with_settings(&rows, &[], query, &Default::default(), &zero_floor);
    assert_eq!(
        ranked_zero.len(),
        1,
        "sim_min=0.0 must still reject zero-overlap entries"
    );
    assert_eq!(ranked_zero[0].0, 1);
}

#[test]
fn centered_mmr_preserves_distinct_topics_on_high_baseline_768d() -> anyhow::Result<()> {
    fn vec768_high_baseline(v1: f32, v2: f32, v3: f32, v4: f32) -> Vec<f32> {
        let mut v = vec![0.0f32; 768];
        v[0] = 0.965;
        let s = (1.0 - 0.965f32 * 0.965).sqrt();
        v[1] = s * v1;
        v[2] = s * v2;
        v[3] = s * v3;
        v[4] = s * v4;
        v
    }
    struct QueryEmbedder;
    impl Embedder for QueryEmbedder {
        fn dims(&self) -> usize {
            768
        }
        fn embed(&self, _text: &str) -> Vec<f32> {
            let mut v = vec![0.0f32; 768];
            v[0] = 0.90;
            v[1] = 0.34;
            v[3] = 0.22;
            v[4] = 0.05;
            let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
            v.into_iter().map(|x| x / n).collect()
        }
    }
    let now = chrono::Utc::now();
    let ts = now.to_rfc3339();
    let make_row =
        |id: &str, emb: Vec<f32>| -> anyhow::Result<(StoredMemory, crate::MemoryEntry)> {
            let mut row = StoredMemory::new_pending(id.into());
            row.local_embedding = Some(emb);
            row.local_importance = "important".into();
            row.local_created_at = ts.clone();
            row.updated_at = ts.clone();
            row.local_title = id.into();
            let entry: crate::MemoryEntry = serde_json::from_value(serde_json::json!({
                "id": id, "kind": "Context", "tags": [], "title": id, "content": id,
                "user": "t", "computer": "t", "project": "", "created_at": ts, "updated_at": ts,
                "emotion": -1.0, "parent_id": "", "importance": "important"
            }))?;
            Ok((row, entry))
        };
    let pairs = vec![
        make_row("dup-1", vec768_high_baseline(1.0, 0.0, 0.0, 0.0))?,
        make_row(
            "dup-2",
            vec768_high_baseline(0.99, (1.0 - 0.99f32 * 0.99).sqrt(), 0.0, 0.0),
        )?,
        make_row("distinct", vec768_high_baseline(0.0, 0.0, 1.0, 0.0))?,
        make_row("filler", vec768_high_baseline(0.0, 0.0, 0.0, 1.0))?,
    ];
    let rows: Vec<StoredMemory> = pairs.iter().map(|(r, _)| r.clone()).collect();
    let keys: std::collections::HashMap<String, crate::MemoryEntry> =
        pairs.into_iter().map(|(_, e)| (e.id.clone(), e)).collect();
    let mut settings = crate::query::QuerySettings::default();
    settings.now = Some(now);
    settings.cos_min = Some(0.40);
    settings.mmr_lambda = 0.50;
    let query = crate::MemoryQuery::new("unrelated query").limit(2);
    let hits = crate::query::MemoryEngine::recall_local_scored(
        &keys,
        &QueryEmbedder,
        &rows,
        &query,
        &settings,
    )?;
    assert_eq!(hits.len(), 2);
    let ids: Vec<_> = hits.iter().map(|(_, e)| e.id.as_str()).collect();
    assert_eq!(ids, vec!["dup-1", "distinct"]);

    let row_refs: Vec<&StoredMemory> = rows.iter().collect();
    let qvec = QueryEmbedder.embed("unrelated query");
    let raw_order = rerank_semantic_with_settings(
        &row_refs,
        &qvec,
        "unrelated query",
        &Default::default(),
        &settings,
    );
    let raw_picked = crate::rank::mmr_select(&raw_order, 2, 0.50, |a, b| {
        cosine_similarity(
            rows[a].local_embedding.as_deref().unwrap_or(&[]),
            rows[b].local_embedding.as_deref().unwrap_or(&[]),
        )
        .max(0.0)
    });
    assert_eq!(
        rows[raw_picked[1]].id, "dup-2",
        "raw MMR fails to suppress near-duplicate under high baseline"
    );
    Ok(())
}

#[test]
fn disabled_cos_gate_preserves_absolute_calibration_on_low_similarity_pool() {
    let mut query = vec![0.0f32; 768];
    query[0] = 1.0;
    let make_low_row = |id: &str, cos: f32| {
        let mut row = StoredMemory::new_pending(id.into());
        let mut v = vec![0.0f32; 768];
        v[0] = cos;
        v[1] = (1.0 - cos * cos).sqrt();
        row.local_embedding = Some(v);
        row.local_title = "unrelated topic".into();
        row
    };
    let r_low = make_low_row("low", 0.10);
    let r_mid = make_low_row("mid", 0.25);
    let r_top = make_low_row("top", 0.30);
    let rows = [&r_low, &r_mid, &r_top];
    for cos_min in [None, Some(0.0)] {
        let mut settings = crate::query::QuerySettings::default();
        settings.cos_min = cos_min;
        settings.fusion = "legacy".into();
        settings.now = Some(chrono::Utc::now());
        // Without a cosine gate, absolute calibration keeps every unrelated row
        // below the default score floor (sim_min=0.10).
        let ranked_filtered = rerank_semantic_with_settings(
            &rows,
            &query,
            "completely different query",
            &Default::default(),
            &settings,
        );
        assert_eq!(
            settings.diagnostics.borrow().dropped_by_cos,
            0,
            "no absolute or median cosine gate drops rows on this path"
        );
        assert_eq!(
            settings.diagnostics.borrow().dropped_by_floor,
            3,
            "all unrelated rows must fall below the score floor"
        );
        assert!(
            ranked_filtered.is_empty(),
            "low-similarity pool must not stretch to 1.0, got {:?}",
            ranked_filtered
        );
        settings.sim_min = 0.0;
        let ranked = rerank_semantic_with_settings(
            &rows,
            &query,
            "completely different query",
            &Default::default(),
            &settings,
        );
        // With the score floor off, every row returns with a calibrated low score.
        assert_eq!(
            ranked.len(),
            3,
            "with sim_min off every admitted row must return"
        );
        assert_eq!(ranked[0].0, 2);
        assert_eq!(ranked[1].0, 1);
        assert_eq!(ranked[2].0, 0);
        assert!(
            ranked[0].1 < 0.20,
            "low-similarity pool must keep calibrated low score, got {}",
            ranked[0].1
        );
        assert!(
            (ranked[0].1 - ranked[2].1) < 0.20,
            "must not stretch low-similarity pool to [0, 1]"
        );
    }
}

#[test]
fn default_path_has_no_cosine_gate_and_lexical_orders_by_bm25() {
    let mut query = vec![0.0f32; 768];
    query[0] = 1.0;
    let make_row = |id: &str, cos: f32, title: &str| {
        let mut row = StoredMemory::new_pending(id.into());
        let mut v = vec![0.0f32; 768];
        v[0] = cos;
        v[1] = (1.0 - cos * cos).sqrt();
        row.local_embedding = Some(v);
        row.local_title = title.into();
        row
    };
    let r0 = make_row("noise-low", 0.72, "Unrelated storage note");
    let r1 = make_row("exact-title", 0.75, "Order export timeout");
    let r2 = make_row("noise-mid", 0.80, "Frontend layout guide");
    let r3 = make_row("noise-high", 0.90, "Database migration log");
    let rows = [&r0, &r1, &r2, &r3];

    // Default path: no 0.40/median cosine gate (respire 3.0 gates nothing);
    // ordering comes from calibrated cosine plus BM25, and the strongest
    // lexical match is admitted even though its cosine sits mid-pack.
    let mut settings = crate::query::QuerySettings::default();
    settings.now = Some(chrono::Utc::now());
    let ranked = rerank_semantic_with_settings(
        &rows,
        &query,
        "Order export timeout",
        &Default::default(),
        &settings,
    );
    assert_eq!(
        settings.diagnostics.borrow().cos_gate,
        0.0,
        "default path must not apply an absolute or median cosine gate"
    );
    assert_eq!(
        settings.diagnostics.borrow().dropped_by_cos,
        0,
        "no default cosine gate means no rows dropped by cosine"
    );
    assert!(
        ranked.iter().any(|(idx, _)| *idx == 1),
        "strong BM25 match must be admitted without a median cosine gate"
    );

    let mut kw_ablated = crate::query::QuerySettings::default();
    kw_ablated.now = Some(chrono::Utc::now());
    kw_ablated.ablate = "kw".into();
    let ranked_ablated = rerank_semantic_with_settings(
        &rows,
        &query,
        "Order export timeout",
        &Default::default(),
        &kw_ablated,
    );
    // With the lexical channel ablated, scores come from calibrated
    // cosine alone: the strongest cosine (0.90) must outrank the mid-pack
    // exact-title row; the gate itself is gone (3.0 gates nothing).
    assert_eq!(
        ranked_ablated[0].0, 3,
        "cosine-only ordering must put the strongest cosine first"
    );

    let mut margin_gated = crate::query::QuerySettings::default();
    margin_gated.now = Some(chrono::Utc::now());
    margin_gated.cos_margin = Some(0.20);
    assert!(
        rerank_semantic_with_settings(
            &rows,
            &query,
            "Order export timeout",
            &Default::default(),
            &margin_gated
        )
        .is_empty(),
        "explicit cos_margin must reject low-margin pool even when kw >= 0.50"
    );

    let mut ratio_gated = crate::query::QuerySettings::default();
    ratio_gated.now = Some(chrono::Utc::now());
    ratio_gated.cos_relative_ratio = Some(0.90);
    let ranked_ratio = rerank_semantic_with_settings(
        &rows,
        &query,
        "Order export timeout",
        &Default::default(),
        &ratio_gated,
    );
    assert!(
        !ranked_ratio.iter().any(|(idx, _)| *idx == 1),
        "explicit cos_relative_ratio must not be bypassed"
    );
}

#[test]
fn explicit_cos_min_with_relative_ratio_uses_ratio_gate() {
    // Regression for the explicit-path composition: when cos_min is set
    // together with cos_relative_ratio, resolve_cos_gate must NOT short-circuit
    // to the absolute floor (rerank.rs early return requires ratio and margin
    // to be absent). The gate becomes max(cos_min, ratio * top): with cos_min
    // 0.40 and ratio 0.90 over a pool whose top cosine is 0.90, the ratio arm
    // yields 0.81, so every row below 0.81 is rejected even though it clears
    // the 0.40 absolute floor. A cos_min short-circuit would admit all four
    // rows and the assertion below would fail.
    let mut query = vec![0.0f32; 768];
    query[0] = 1.0;
    let make_row = |id: &str, cos: f32, title: &str| {
        let mut row = StoredMemory::new_pending(id.into());
        let mut v = vec![0.0f32; 768];
        v[0] = cos;
        v[1] = (1.0 - cos * cos).sqrt();
        row.local_embedding = Some(v);
        row.local_title = title.into();
        row
    };
    let r0 = make_row("noise-low", 0.72, "Unrelated storage note");
    let r1 = make_row("exact-title", 0.75, "Order export timeout");
    let r2 = make_row("noise-mid", 0.80, "Frontend layout guide");
    let r3 = make_row("noise-high", 0.90, "Database migration log");
    let rows = [&r0, &r1, &r2, &r3];

    let mut settings = crate::query::QuerySettings::default();
    settings.now = Some(chrono::Utc::now());
    settings.cos_min = Some(0.40);
    settings.cos_relative_ratio = Some(0.90);
    let ranked = rerank_semantic_with_settings(
        &rows,
        &query,
        "Order export timeout",
        &Default::default(),
        &settings,
    );
    let gate = settings.diagnostics.borrow().cos_gate;
    assert!(
        gate > 0.40,
        "cos_min + cos_relative_ratio must compose to the ratio gate, got cos_gate {gate}"
    );
    let admitted: Vec<usize> = ranked.iter().map(|(idx, _)| *idx).collect();
    assert!(
        admitted.contains(&3),
        "the top-cosine row must survive the composed gate, got admitted {admitted:?}"
    );
    assert!(
        !admitted.contains(&0) && !admitted.contains(&1) && !admitted.contains(&2),
        "rows below ratio * top must be rejected even when they clear cos_min, got admitted {admitted:?}"
    );
}

#[test]
fn granite_narrow_band_separates_target_without_cosine_gate() {
    // granite-311m-r2 style pool: every cosine sits inside a narrow 0.73-0.90
    // band, so an absolute or median gate would saturate or drop the pool.
    fn vec768_with_cos(cos: f32) -> Vec<f32> {
        let mut v = vec![0.0f32; 768];
        v[0] = cos;
        v[1] = (1.0 - cos * cos).max(0.0).sqrt();
        v
    }
    let query_vec = vec768_with_cos(1.0);
    let now = chrono::Utc::now();
    let recent = now.to_rfc3339();
    let make_row = |id: &str, cos: f32, created: &str, title: &str| {
        let mut row = StoredMemory::new_pending(id.into());
        row.local_embedding = Some(vec768_with_cos(cos));
        row.local_created_at = created.into();
        row.updated_at = created.into();
        row.local_title = title.into();
        row
    };
    let rows = vec![
        make_row("noise-a", 0.73, &recent, "Background noise A"),
        make_row("noise-b", 0.77, &recent, "Background noise B"),
        make_row("noise-c", 0.80, &recent, "Background noise C"),
        make_row("related", 0.85, &recent, "Related note"),
        make_row("noise-d", 0.88, &recent, "Background noise D"),
        make_row("target", 0.90, &recent, "Target note"),
    ];
    let refs: Vec<&StoredMemory> = rows.iter().collect();
    let settings = crate::query::QuerySettings::default().with_model_calibration("granite-311m-r2");
    let ranked = rerank_semantic_with_settings_at(
        &refs,
        &query_vec,
        "query without exact lexical match",
        &Default::default(),
        &settings,
        now,
    );
    assert_eq!(
        settings.diagnostics.borrow().cos_gate,
        0.0,
        "narrow granite band must not trigger an absolute or median gate"
    );
    assert_eq!(
        settings.diagnostics.borrow().dropped_by_cos,
        0,
        "narrow band rows must not be dropped by cosine"
    );
    assert_eq!(
        ranked[0].0, 5,
        "highest cosine (0.90) must rank first in a narrow band"
    );
    let related = ranked
        .iter()
        .find(|(idx, _)| *idx == 3)
        .map(|(_, score)| *score)
        .unwrap_or(0.0);
    let noise = ranked
        .iter()
        .find(|(idx, _)| *idx == 2)
        .map(|(_, score)| *score)
        .unwrap_or(0.0);
    assert!(
        ranked[0].1 > related + 0.10,
        "target must separate from the 0.85 related row"
    );
    assert!(
        ranked[0].1 > noise + 0.15,
        "target must separate from mid-band noise"
    );
    assert!(
        ranked[0].1 < 1.0,
        "narrow band must not saturate the top score at 1.0"
    );
}

#[test]
fn all_equal_cosine_pool_degrades_without_panic() {
    // Equal cosines below the Granite noise floor carry no semantic evidence.
    fn vec768_with_cos(cos: f32) -> Vec<f32> {
        let mut v = vec![0.0f32; 768];
        v[0] = cos;
        v[1] = (1.0 - cos * cos).max(0.0).sqrt();
        v
    }
    let query_vec = vec768_with_cos(1.0);
    let now = chrono::Utc::now();
    let recent = now.to_rfc3339();
    let older = (now - chrono::Duration::days(30)).to_rfc3339();
    let make_row = |id: &str, created: &str, title: &str| {
        let mut row = StoredMemory::new_pending(id.into());
        row.local_embedding = Some(vec768_with_cos(0.80));
        row.local_created_at = created.into();
        row.updated_at = created.into();
        row.local_title = title.into();
        row
    };
    let rows = vec![
        make_row("old-note", &older, "Older equal note"),
        make_row("new-note", &recent, "Newer equal note"),
        make_row("third-note", &recent, "Third equal note"),
    ];
    let refs: Vec<&StoredMemory> = rows.iter().collect();
    let mut settings =
        crate::query::QuerySettings::default().with_model_calibration("granite-311m-r2");
    settings.now = Some(now);
    settings.sim_min = 0.0;
    settings.debug_score = true;
    let ranked = rerank_semantic_with_settings_at(
        &refs,
        &query_vec,
        "query without exact lexical match",
        &Default::default(),
        &settings,
        now,
    );
    assert_eq!(
        settings.diagnostics.borrow().dropped_by_cos,
        0,
        "an all-equal pool must not drop rows by cosine"
    );
    assert!(
        !ranked.is_empty(),
        "with sim_min off the equal pool must return finite scores"
    );
    for (idx, score) in &ranked {
        assert!(score.is_finite(), "row {} must have a finite score", idx);
        assert!(*score <= 1.0, "row {} score must stay within [0, 1]", idx);
        assert_eq!(
            *score, 0.0,
            "cosine below the model floor has no semantic evidence or auxiliary allowance"
        );
    }
    let scores = settings.diagnostics.borrow();
    for row in &scores.scores {
        assert_eq!(
            row["sem"], 0.0,
            "cosine below the model floor must map the semantic anchor to zero"
        );
        assert_eq!(
            row["stretch"], 0.0,
            "cosine below the model floor must map stretch to zero"
        );
    }
    // Ordering falls back to the stable index tie-break: no row may be dropped
    // or reordered by a fabricated semantic spread.
    assert_eq!(
        ranked.iter().map(|(idx, _)| *idx).collect::<Vec<_>>(),
        vec![0, 1, 2]
    );
}

#[test]
fn no_cosine_gate_orders_by_lexical_and_recency() {
    // With no cosine gate and no usable vector signal, ordering must come from
    // the BM25/keyword channel and the recency aux channel, not from a
    // fabricated semantic spread.
    let make_row = |id: &str, title: &str, created: &str| {
        let mut row = StoredMemory::new_pending(id.into());
        row.local_title = title.into();
        row.local_created_at = created.into();
        row.updated_at = created.into();
        row
    };
    let now = chrono::Utc::now();
    let recent = now.to_rfc3339();
    let older = (now - chrono::Duration::days(60)).to_rfc3339();
    let rows = vec![
        make_row("weak-old", "Frontend layout guide", &older),
        make_row("strong-old", "Order export timeout", &older),
        make_row("strong-new", "Order export timeout", &recent),
    ];
    let refs: Vec<&StoredMemory> = rows.iter().collect();
    let mut settings = crate::query::QuerySettings::default();
    settings.now = Some(now);
    let ranked = rerank_semantic_with_settings(
        &refs,
        &[],
        "Order export timeout",
        &Default::default(),
        &settings,
    );
    assert_eq!(
        settings.diagnostics.borrow().cos_gate,
        0.0,
        "default path must not apply a cosine gate"
    );
    assert_eq!(
        ranked.len(),
        2,
        "the weaker lexical match must be rejected by the score floor, not by a cosine gate"
    );
    assert!(
        ranked.iter().all(|(idx, _)| *idx != 0),
        "the weaker lexical match must not pass the score floor"
    );
    assert_eq!(
        ranked[0].0, 1,
        "the strong lexical match must rank first by its deterministic index tie-break"
    );
    assert_eq!(
        ranked[1].0, 2,
        "the identical strong lexical match must follow in index order"
    );
}
