use super::*;
use anyhow::Context;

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
    assert_eq!(EmbeddingSource::model_id(&embedder), Some("granite-311m-r2"));
    let default_wire = serde_json::to_value(crate::query::QuerySettings::default())?;
    let override_settings = crate::query::QuerySettings::default().with_model_calibration("m3");
    assert_eq!(serde_json::to_value(&override_settings)?, default_wire);
    let roundtrip: crate::query::QuerySettings = serde_json::from_value(default_wire)?;
    assert_eq!(roundtrip.resolved_calibration.get(), None);
    let keys = std::collections::HashMap::<String, crate::MemoryEntry>::new();
    let rows = Vec::<StoredMemory>::new();
    let query = crate::MemoryQuery::new("probe");
    for scored in [false, true] {
        for settings in [crate::query::QuerySettings::default(), override_settings.clone()] {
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
        assert_eq!(ranked[0].1, ranked[1].1, "ablation must remove lexical evidence");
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
    assert_eq!(settings.diagnostics.borrow().tiers, ["important", "normal", "trivial"]);
    let diagnostics = settings.diagnostics.borrow();
    for (index, row) in rows.iter().enumerate() {
        let score = diagnostics
            .scores
            .iter()
            .find(|score| score["id"] == row.id)
            .context("missing tier score diagnostics")?;
        let kw = score["kw"].as_f64().context("missing numeric keyword score")? as f32;
        assert!((kw - expected[index]).abs() < 1e-6, "{} lost absolute BM25 coverage", row.id);
    }
    let score_for = |id: &str| {
        hits.iter().find(|(_, entry)| entry.id == id).map(|hit| hit.0).context("missing tier hit")
    };
    assert!((score_for("important-hit")? - score_for("normal-hit")?).abs() < 1e-6);
    assert!((score_for("important-hit")? - score_for("trivial-hit")?).abs() < 1e-6);
    Ok(())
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
    assert_eq!(ranked[0].0, 5, "highest cosine (0.90) must rank first in a narrow band");
    let related = ranked.iter().find(|(idx, _)| *idx == 3).map(|(_, score)| *score).unwrap_or(0.0);
    let noise = ranked.iter().find(|(idx, _)| *idx == 2).map(|(_, score)| *score).unwrap_or(0.0);
    assert!(ranked[0].1 > related + 0.10, "target must separate from the 0.85 related row");
    assert!(ranked[0].1 > noise + 0.15, "target must separate from mid-band noise");
    assert!(ranked[0].1 < 1.0, "narrow band must not saturate the top score at 1.0");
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
    assert!(!ranked.is_empty(), "with sim_min off the equal pool must return finite scores");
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
        assert_eq!(row["stretch"], 0.0, "cosine below the model floor must map stretch to zero");
    }
    // Ordering falls back to the stable index tie-break: no row may be dropped
    // or reordered by a fabricated semantic spread.
    assert_eq!(ranked.iter().map(|(idx, _)| *idx).collect::<Vec<_>>(), vec![0, 1, 2]);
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
    assert_eq!(ranked[1].0, 2, "the identical strong lexical match must follow in index order");
}
