use super::{StoredMemory, cosine_similarity};

/// Absolute semantic scale for the active embedding family.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelCalibration {
    pub noise_floor: f32,
    pub full_scale_cos: f32,
}

impl ModelCalibration {
    pub const DEFAULT: Self = Self {
        noise_floor: 0.20,
        full_scale_cos: 1.00,
    };

    pub fn is_known_family(model: &str) -> bool {
        Self::for_model(Some(model)) != Self::DEFAULT
    }

    pub fn for_model(model: Option<&str>) -> Self {
        let Some(model) = model else {
            return Self::DEFAULT;
        };
        let lower = model.trim().to_ascii_lowercase();
        let model = lower.rsplit_once('/').map_or(lower.as_str(), |(_, tail)| tail);
        if model.starts_with("test-hash:") || model.starts_with("fixture-") {
            return Self::DEFAULT;
        }
        let (noise_floor, full_scale_cos) =
            if model.contains("granite-embedding-311m") || model.contains("granite-311m") {
                (0.825, 0.890)
            } else if model.contains("granite") {
                (0.815, 0.885)
            } else if model.contains("bge-base-zh")
                || model.contains("bge-small-zh")
                || model.contains("bge-large-zh")
            {
                (0.450, 0.760)
            } else if matches!(model, "m3" | "m3-mlx")
                || model.contains("bge-m3")
                || model.starts_with("bge-")
            {
                (0.420, 0.750)
            } else {
                return Self::DEFAULT;
            };
        Self {
            noise_floor,
            full_scale_cos,
        }
    }
}

pub(super) fn entry_cosine(entry: &StoredMemory, query: &[f32]) -> Option<f32> {
    if query.is_empty() {
        return None;
    }
    entry
        .local_embedding
        .iter()
        .chain(entry.local_chunks.iter())
        .filter(|vector| !vector.is_empty())
        .map(|vector| cosine_similarity(vector, query).max(0.0))
        .reduce(f32::max)
}

/// Bounds always cover the full authorized pool, regardless of admission.
pub fn resolve_cos_bounds(entries: &[&StoredMemory], query: &[f32], _cos_min: f32) -> (f32, f32) {
    let cosines: Vec<_> = entries
        .iter()
        .map(|entry| entry_cosine(entry, query))
        .collect();
    pool_cos_bounds(&cosines)
}

pub(super) fn pool_cos_bounds(cosines: &[Option<f32>]) -> (f32, f32) {
    cosines
        .iter()
        .flatten()
        .copied()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(min, max), cos| {
            (min.min(cos), max.max(cos))
        })
}

/// Optional gates resolve once over the full pool, before importance tiers.
pub fn resolve_cos_gate(
    entries: &[&StoredMemory],
    query: &[f32],
    settings: &crate::query::QuerySettings,
) -> f32 {
    if settings.cos_min.is_none()
        && settings.cos_relative_ratio.is_none()
        && settings.cos_margin.is_none()
    {
        return 0.0;
    }
    let absolute = settings.cos_min.unwrap_or(0.0);
    if settings.cos_relative_ratio.is_none() && settings.cos_margin.is_none() {
        return absolute;
    }
    let ratio = settings.cos_relative_ratio.unwrap_or(0.0);
    if settings.cos_margin.is_none() {
        let top = entries
            .iter()
            .filter_map(|entry| entry_cosine(entry, query))
            .reduce(f32::max);
        return top.map_or(absolute, |top| absolute.max(ratio * top));
    }
    let mut values: Vec<_> = entries
        .iter()
        .filter_map(|entry| entry_cosine(entry, query))
        .collect();
    values.sort_by(f32::total_cmp);
    let Some(top) = values.last().copied() else {
        return absolute;
    };
    let middle = values.len() / 2;
    let median = if values.len() % 2 == 0 {
        (values[middle - 1] + values[middle]) / 2.0
    } else {
        values[middle]
    };
    if settings
        .cos_margin
        .is_some_and(|margin| top - median < margin)
    {
        return 1.0 + f32::EPSILON;
    }
    absolute.max(ratio * top)
}

pub(super) fn stretch_cosine(cosine: f32, pool_max: f32, calibration: ModelCalibration) -> f32 {
    let floor = calibration.noise_floor;
    let ceiling = pool_max.max(calibration.full_scale_cos);
    let span = ceiling - floor;
    if cosine > floor && span > 1e-6 {
        ((cosine - floor) / span).clamp(0.0, 1.0)
    } else {
        0.0
    }
}
