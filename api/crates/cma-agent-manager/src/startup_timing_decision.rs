//! Select the payload-free startup observations.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_timing_decision_spec.rs");

// Rule — Warn only when image-origin qualification is enabled with no managed update scope.
#[cfg_attr(verus_keep_ghost, verus_spec(warn => ensures scope_warning_rule(mode, origin_enabled, warn)))]
pub fn startup_scope_warns(mode: &str, origin_enabled: bool) -> bool {
    origin_enabled && mode == "disabled"
}

// Rule — A successful phase advances the startup progress deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(progress => ensures phase_progress_rule(outcome, progress)))]
pub fn startup_phase_advances(outcome: &str) -> bool {
    outcome == "ok"
}

// Rule — Report an unfinished dropped phase as cancelled and suppress a second report after finish.
#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures phase_drop_rule(finished, label)))]
pub fn startup_phase_drop(finished: bool) -> Option<&'static str> {
    if finished {
        None
    } else {
        Some("cancelled")
    }
}

// Rule — The result of the awaited phase determines its exact status label.
#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures phase_completion_rule(success, label)))]
pub fn startup_phase_label(success: bool) -> &'static str {
    if success {
        "ok"
    } else {
        "error"
    }
}

// Rule — Publish the original item count and mark it known only when the observation supplied it.
#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures phase_item_count_rule(count, fields)))]
pub fn startup_phase_item_count(count: Option<usize>) -> (usize, bool) {
    (count.unwrap_or(0), count.is_some())
}
