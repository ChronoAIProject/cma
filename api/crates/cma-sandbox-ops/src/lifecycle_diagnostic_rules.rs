//! Evidence and public text rules for the initial lifecycle preparation failure.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_diagnostic_rules_spec.rs");

// Rule — Only the same Agent's latest nonzero failure sequence and matching timestamp, observed before or at the operation update, can report setup failure before first readiness.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_diagnostic_fresh_rule(failed_before_ready, same_agent, last_seq, observed_seq, same_time, occurred, updated_ms, result)))]
pub fn lifecycle_diagnostic_fresh(
    failed_before_ready: bool,
    same_agent: bool,
    last_seq: u64,
    observed_seq: u64,
    same_time: bool,
    occurred: u64,
    updated_ms: i64,
) -> bool {
    failed_before_ready
        && same_agent
        && last_seq == observed_seq
        && observed_seq > 0
        && same_time
        && updated_ms >= 0
        && occurred <= updated_ms as u64 / 1_000
}

// Rule — Initial preparation must match the authoritative failure; only the known runtime categories may appear in the public diagnostic.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_preparation_category_rule(same_failure, class, result)))]
pub fn lifecycle_preparation_category(same_failure: bool, class: &str) -> Option<&'static str> {
    if !same_failure {
        return None;
    }
    if class == "agent_runtime_rejected" {
        Some("agent_runtime_rejected")
    } else if class == "agent_runtime_unsupported" {
        Some("agent_runtime_unsupported")
    } else if class == "agent_runtime_unavailable" {
        Some("agent_runtime_unavailable")
    } else if class == "agent_runtime_contract_mismatch" {
        Some("agent_runtime_contract_mismatch")
    } else {
        Some("agent_preparation_failed")
    }
}

// Rule — An initial Starting-to-Failed status change can report the admitted deadline or receiver refusal, with fixed public text and no raw cause.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_startup_diagnostic_rule(initial_transition, class, result)))]
pub fn lifecycle_startup_diagnostic(initial_transition: bool, class: &str) -> Option<&'static str> {
    if !initial_transition {
        return None;
    }
    if class == "agent_startup_deadline" {
        Some("agent_startup_deadline: The admitted Agent startup deadline elapsed.")
    } else if class == "agent_startup_refused" {
        Some("agent_startup_refused: The receiver refused the admitted Agent startup.")
    } else {
        None
    }
}
