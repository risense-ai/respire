use super::calibration::stretch_cosine;
use super::{ModelCalibration, StoredMemory, resolve_cos_bounds, resolve_cos_gate};
use crate::query::QuerySettings;

#[test]
fn model_calibration_matches_families_aliases_and_provider_ids() {
    for (models, expected) in [
        (
            &[
                "granite-311m-r2",
                " IBM/GRANITE-EMBEDDING-311M-MULTILINGUAL ",
                "granite-311m",
            ][..],
            (0.825, 0.890),
        ),
        (
            &[
                "granite-97m-r2",
                "ibm/granite-embedding-97m-multilingual",
                "granite-97m",
                "granite-other",
            ][..],
            (0.815, 0.885),
        ),
        (
            &[
                "m3",
                "m3-mlx",
                "bge-m3",
                "bge-m3-distill-8l",
                "BAAI/BGE-M3",
                "bge-large-en-v1.5",
            ][..],
            (0.420, 0.750),
        ),
        (
            &[
                "bge-base-zh-v1.5",
                "bge-small-zh-v1.5",
                "BAAI/bge-large-zh-v1.5",
            ][..],
            (0.450, 0.760),
        ),
    ] {
        for model in models {
            assert!(ModelCalibration::is_known_family(model), "{model}");
            let calibration = ModelCalibration::for_model(Some(model));
            assert_eq!(
                (calibration.noise_floor, calibration.full_scale_cos),
                expected,
                "{model}"
            );
        }
    }
    assert_eq!(ModelCalibration::for_model(None), ModelCalibration::DEFAULT);
    for model in [
        "",
        "unknown",
        "test-hash:768",
        "fixture-granite-311m",
        "test-hash:bge-m3",
    ] {
        assert!(!ModelCalibration::is_known_family(model));
        assert_eq!(
            ModelCalibration::for_model(Some(model)),
            ModelCalibration::DEFAULT
        );
    }
}

#[test]
fn semantic_calibration_preserves_absolute_evidence_in_small_and_equal_pools() {
    let calibration = ModelCalibration::for_model(Some("granite-311m-r2"));
    for cosine in [0.74, 0.78, 0.81, calibration.noise_floor] {
        assert_eq!(stretch_cosine(cosine, cosine, calibration), 0.0);
    }
    assert_eq!(stretch_cosine(0.92, 0.92, calibration), 1.0);
    assert_eq!(
        stretch_cosine(0.87, 0.87, calibration),
        stretch_cosine(0.87, 0.88, calibration)
    );
    assert!(stretch_cosine(0.87, 0.91, calibration) < stretch_cosine(0.87, 0.89, calibration));
    assert_eq!(stretch_cosine(0.10, 0.30, ModelCalibration::DEFAULT), 0.0);
    assert!(stretch_cosine(0.30, 0.30, ModelCalibration::DEFAULT) < 0.20);
}

#[test]
fn cosine_gate_paths_keep_explicit_semantics_without_adaptive_floor() {
    let make_row = |cosine: f32| {
        let mut row = StoredMemory::new_pending(format!("row-{cosine}"));
        row.local_embedding = Some(vec![cosine, (1.0 - cosine * cosine).sqrt()]);
        row
    };
    let rows = [make_row(0.50), make_row(0.70), make_row(0.90)];
    let refs: Vec<_> = rows.iter().collect();
    let query = [1.0, 0.0];
    let mut settings = QuerySettings::default();
    assert_eq!(resolve_cos_gate(&refs, &query, &settings), 0.0);
    settings.cos_min = Some(0.20);
    assert_eq!(resolve_cos_gate(&refs, &query, &settings), 0.20);
    settings.cos_relative_ratio = Some(0.90);
    assert!((resolve_cos_gate(&refs, &query, &settings) - 0.81).abs() < 1e-6);
    settings.cos_margin = Some(0.30);
    assert_eq!(
        resolve_cos_gate(&refs, &query, &settings),
        1.0 + f32::EPSILON
    );
    settings.cos_margin = Some(0.10);
    assert!((resolve_cos_gate(&refs, &query, &settings) - 0.81).abs() < 1e-6);
    settings.cos_relative_ratio = None;
    assert_eq!(resolve_cos_gate(&refs, &query, &settings), 0.20);
    assert_eq!(resolve_cos_gate(&[], &query, &settings), 0.20);
    let bounds = resolve_cos_bounds(&refs, &query, 0.81);
    assert!((bounds.0 - 0.50).abs() < 1e-6 && (bounds.1 - 0.90).abs() < 1e-6);
    let mut even = refs.clone();
    even.push(refs[2]);
    settings.cos_margin = Some(0.15);
    assert_eq!(
        resolve_cos_gate(&even, &query, &settings),
        1.0 + f32::EPSILON
    );
}
