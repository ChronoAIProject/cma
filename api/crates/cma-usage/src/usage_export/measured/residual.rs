//! Residual measured support on the endpoints of the physical and lifecycle spans.
use crate::{
    range::Range,
    usage_export::{
        completeness_rules::retained_text_matches,
        measured_residual_rules::{
            measured_extent_millis, measured_residual_extend, measured_residual_span,
        },
    },
};

// formal: blocked — Standard-library sorting and deduplication produce the elementary spans. measured_residual_span and measured_residual_extend prove their inclusion and merging. | measured_usage::measured_residual_intervals_preserve_containment_and_adjacency
pub fn residual_ranges(physical: &[Range], existing: &[Range], bucket: Range) -> Vec<Range> {
    let mut endpoints = vec![bucket.from, bucket.to];
    for interval in physical.iter().chain(existing) {
        endpoints.push(interval.from);
        endpoints.push(interval.to);
    }
    endpoints.sort_unstable();
    endpoints.dedup();
    let mut result: Vec<Range> = vec![];
    for points in endpoints.windows(2) {
        let span = Range {
            from: points[0],
            to: points[1],
        };
        if !measured_residual_span(physical, existing, bucket, span) {
            continue;
        }
        if let Some(last) = result.last_mut() {
            if let Some(joined) = measured_residual_extend(*last, span) {
                *last = joined;
                continue;
            }
        }
        result.push(span);
    }
    result
}

// formal: blocked — Rust ToString and Iterator::sum carry the original total into a decimal. measured_extent_millis proves the scaling limit; retained_text_matches proves exact decimal comparison. | measured_usage::measured_extent_requires_exact_decimal_and_unsigned_bounds
pub fn measured_extent_matches(
    existing: &[Range],
    residual: &[Range],
    expected_ms: &str,
) -> Option<bool> {
    let seconds = existing
        .iter()
        .chain(residual)
        .map(|range| range.seconds())
        .sum();
    let millis = measured_extent_millis(seconds)?;
    Some(retained_text_matches(
        Some(expected_ms),
        &millis.to_string(),
    ))
}
