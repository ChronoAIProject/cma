#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("external_event_diagnostic_policy_spec.rs");

// Rule — Record completed default phases and the total phase even when dropped.
#[cfg_attr(verus_keep_ghost, verus_spec(emit => ensures event_phase_emitted_rule(phase, completed, emit)))]
pub fn event_phase_emitted(phase: &str, completed: bool) -> bool {
    completed || phase == "total"
}

// Rule — The start line has no refusal reason. Later lines keep the exact recorded reason.
#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures event_phase_reason_rule(outcome, reason, label)))]
pub fn event_phase_reason<'a>(outcome: &str, reason: &'a str) -> &'a str {
    if outcome == "started" {
        "none"
    } else {
        reason
    }
}
