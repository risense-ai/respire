use super::attention::{HeadRow, score_attention};
use crate::query::QuerySettings;

#[test]
fn attention_preserves_absolute_relevance_and_strong_lexical_fallback() {
    for fusion in ["attention", "attention_anchor", "auto"] {
        let settings = QuerySettings {
            fusion: fusion.into(),
            ..Default::default()
        };
        let routing = super::routing("unrelated query", &settings);
        for (stretch, kw, semantic, base) in [
            (0.0, 0.0, 0.0, 0.0),
            (0.0, 0.04, 0.02, 0.02),
            (0.0, 1.0, 0.50, 0.45),
            (1.0, 0.0, 0.50, 0.45),
        ] {
            let rows = [HeadRow {
                idx: 0,
                pending: false,
                stretch,
                kw,
                semantic,
                recency: 1.0,
                hot: 0.0,
                tree_axis: 0.005,
                rrf: 0.0,
                aux: 0.0,
                admitted: true,
                legacy_score: base,
            }];
            let (active, scores) = score_attention(
                &rows,
                rows.len(),
                "unrelated query",
                &settings,
                &routing,
                &Default::default(),
                0.80,
            );
            assert!(active, "{fusion}");
            assert_eq!(
                scores.get(&0),
                Some(&base),
                "{fusion} must preserve absolute evidence"
            );
        }
    }
}
