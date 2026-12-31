//! Qualify the identities presented to a Sandbox operation receiver.

use cma_sandbox_domain::lease::MajorOpKind;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receiver_acquisition_rules_spec.rs");

// Rule — A Sandbox receiver reads a candidate only for its exact parent.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures receiver_candidate_parent_rule(candidate, parent, accepted)))]
pub fn receiver_candidate_parent(candidate: &str, parent: &str) -> bool {
    candidate == parent
}

// Rule — Retirement never enters receiver acquisition. A pinned operation must match the durable ID.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures receiver_operation_admitted_rule(expected, durable, kind, accepted)))]
pub fn receiver_operation_admitted(
    expected: Option<&str>,
    durable: &str,
    kind: MajorOpKind,
) -> bool {
    let expected_matches = match expected {
        Some(expected) => expected == durable,
        None => true,
    };
    expected_matches && !matches!(kind, MajorOpKind::RetireSandbox)
}
