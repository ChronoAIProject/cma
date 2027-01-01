use super::home_export_job_shape::{export_shapes_match, ExportShapeField};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("reclaimer_refresh_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReclaimerIdentity<'a> {
    pub uid: &'a str,
    pub generation: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reclaimer_refresh_rule(
    original, current, original_shape@, current_shape@, spec_equal, version, result
)))]
pub fn reclaimer_refresh<T>(
    original: ReclaimerIdentity<'_>,
    current: ReclaimerIdentity<'_>,
    original_shape: &[ExportShapeField<'_>],
    current_shape: &[ExportShapeField<'_>],
    spec_equal: bool,
    version: T,
) -> Option<T> {
    if original.uid == current.uid
        && original.generation == current.generation
        && export_shapes_match(original_shape, current_shape)
        && spec_equal
    {
        Some(version)
    } else {
        None
    }
}
