//! Exact rollback identity comparison before returning sealed provider finality.
use crate::home_export_job_shape::{export_shapes_match, ExportShapeField};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_allocation_rules_spec.rs");

// Rule — Every captured rollback authority field must match in order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures create_finality_identity_rule(captured@, requested@, result)))]
pub fn create_finality_identity_matches(
    captured: &[ExportShapeField<'_>],
    requested: &[ExportShapeField<'_>],
) -> bool {
    export_shapes_match(captured, requested)
}
