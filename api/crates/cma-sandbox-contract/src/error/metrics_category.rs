use super::ContextCategory;
use crate::sandbox_metrics::MetricsExportError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("metrics_category_spec.rs");

// Rule — Reject an invalid metrics selection and report an invalid response as unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(category => ensures metrics_error_category_rule(error, category)))]
pub fn metrics_error_category(error: MetricsExportError) -> ContextCategory {
    match error {
        MetricsExportError::InvalidSelection => ContextCategory::Rejected,
        MetricsExportError::InvalidResponse => ContextCategory::Unavailable,
    }
}
