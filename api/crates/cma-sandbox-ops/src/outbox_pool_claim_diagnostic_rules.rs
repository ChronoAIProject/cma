//! Select the bounded pool claim diagnostic from its original custody evidence.

use cma_types::OutboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_pool_claim_diagnostic_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DiagnosticGuardRoute<T> {
    Refused(&'static str),
    Describe(T),
}

// Rule — Read the guard collection only when the sampled leases yielded a guard key.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures diagnostic_guard_query_rule(keys, read)))]
pub fn diagnostic_guard_query(keys: usize) -> bool {
    keys > 0
}

// Rule — A diagnostic guard key uses the original nonnegative stored lease fence.
#[cfg_attr(verus_keep_ghost, verus_spec(fence => ensures diagnostic_fence_rule(stored, fence)))]
pub fn diagnostic_fence(stored: i64) -> Option<u64> {
    if stored < 0 {
        None
    } else {
        Some(stored as u64)
    }
}

// Rule — Describe only a present guard whose stored claim key is exactly the leased claim key.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures diagnostic_guard_route_rule(expected, observed, route)))]
pub fn diagnostic_guard_route<T>(
    expected: &str,
    observed: Option<Option<(&str, T)>>,
) -> DiagnosticGuardRoute<T> {
    match observed {
        None => DiagnosticGuardRoute::Refused("guard_missing"),
        Some(Some((claim, guard))) if claim == expected => DiagnosticGuardRoute::Describe(guard),
        Some(_) => DiagnosticGuardRoute::Refused("guard_mismatch"),
    }
}

// Rule — Use the original stored refill discriminator to select the fixed operation label.
#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures diagnostic_origin_label_rule(refill, label)))]
pub fn diagnostic_origin_label(refill: Option<bool>) -> &'static str {
    match refill {
        Some(true) => "prepared_refill",
        Some(false) => "provision_sandbox",
        None => "unknown",
    }
}

// Rule — A recognized stored status keeps its canonical label and an unreadable status is unknown.
#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures diagnostic_status_label_rule(status, label)))]
pub fn diagnostic_status_label(status: Option<OutboxStatus>) -> &'static str {
    match status {
        Some(status) => status.as_str(),
        None => "unknown",
    }
}
