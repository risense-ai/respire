use super::*;

pub(super) struct HeadRow {
    pub(super) idx: usize,
    pub(super) pending: bool,
    pub(super) stretch: f32,
    pub(super) kw: f32,
    pub(super) semantic: f32,
    pub(super) recency: f32,
    pub(super) hot: f32,
    pub(super) tree_axis: f32,
    pub(super) rrf: f32,
    pub(super) aux: f32,
    pub(super) admitted: bool,
    pub(super) legacy_score: f32,
}

pub(super) fn score_attention(
    rows: &[HeadRow],
    pool_size: usize,
    query_text: &str,
    settings: &crate::query::QuerySettings,
    routing: &respire_protocol::RecallRouting,
    ablate: &std::collections::HashSet<&str>,
    w_sem: f32,
) -> (bool, std::collections::HashMap<usize, f32>) {
    // Attention fusion: heads produce distributions over admitted candidates;
    // independent gates (not shares) decide how much each prior matters for this
    // query. Semantic relevance stays the residual anchor so priors cannot
    // manufacture relevance for unrelated rows.
    let mode = settings.fusion.as_str();
    let anchor = mode == "attention_anchor";
    let compute_attention = matches!(mode, "attention" | "attention_anchor" | "auto")
        && w_sem > 0.0
        && !ablate.contains("semantic")
        && (mode != "auto" || auto_attention_gate(pool_size, query_text));
    let mut attention_scores: std::collections::HashMap<usize, f32> = Default::default();
    if compute_attention {
        let admitted_rows: Vec<&HeadRow> = rows
            .iter()
            .filter(|row| row.admitted && !row.pending)
            .collect();
        if !admitted_rows.is_empty() {
            let temperature = settings.fusion_temperature;
            let values = |pick: fn(&HeadRow) -> f32| {
                admitted_rows
                    .iter()
                    .map(|row| pick(row))
                    .collect::<Vec<_>>()
            };
            // `attention_anchor` keeps the proven legacy semantic+lexical blend
            // as the relevance anchor and lets only the prior heads attend.
            let semantic_source = if anchor {
                head_distribution(&values(|row| row.semantic), temperature)
            } else {
                head_distribution(&values(|row| row.stretch), temperature)
            };
            let semantic = semantic_source;
            let lexical = head_distribution(&values(|row| row.kw), temperature);
            let recency = head_distribution(&values(|row| row.recency), temperature);
            let hot = head_distribution(&values(|row| row.hot), temperature);
            let tree = head_distribution(&values(|row| row.tree_axis), temperature);
            let lexical_active = admitted_rows.iter().any(|row| row.kw > 0.0);
            let hot_active = admitted_rows.iter().any(|row| row.hot > 0.0);
            let tree_active = admitted_rows.iter().any(|row| row.tree_axis > 0.0);
            let gate_recency: f32 = if ablate.contains("recency") {
                0.0
            } else if routing.temporal {
                settings.fusion_gate_recency_temporal
            } else if routing.route_on {
                settings.fusion_gate_recency
            } else {
                0.35
            };
            let gate_hot: f32 = if ablate.contains("hot") || !hot_active {
                0.0
            } else {
                settings.fusion_gate_hot
            };
            let gate_tree: f32 = if ablate.contains("tree") || !tree_active {
                0.0
            } else {
                settings.fusion_gate_tree
            };
            let gate_mass = (gate_recency + gate_hot + gate_tree).max(f32::EPSILON);
            // Temporal questions may lean harder on the time head; the lexical
            // share is independent, so raising one does not lower the other.
            let alpha = if routing.temporal {
                (settings.fusion_alpha + settings.fusion_temporal_alpha)
                    .min(1.0 - settings.fusion_beta)
            } else {
                settings.fusion_alpha
            };
            let beta = if anchor || ablate.contains("kw") || !lexical_active {
                0.0
            } else {
                settings.fusion_beta
            };
            let residual = (1.0 - alpha - beta).max(0.0);
            let fused: Vec<f32> = (0..admitted_rows.len())
                .map(|position| {
                    let prior = (gate_recency * recency[position]
                        + gate_hot * hot[position]
                        + gate_tree * tree[position])
                        / gate_mass;
                    residual * semantic[position] + beta * lexical[position] + alpha * prior
                })
                .collect();
            let peak = fused.iter().copied().fold(0.0, f32::max).max(f32::EPSILON);
            for (position, row) in admitted_rows.iter().enumerate() {
                // Relative attention may reorder evidence, but cannot create relevance.
                attention_scores.insert(row.idx, (fused[position] / peak).min(row.legacy_score));
            }
        }
    }
    (compute_attention, attention_scores)
}
