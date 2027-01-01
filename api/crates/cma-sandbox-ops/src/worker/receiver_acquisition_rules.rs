//! Qualify the identities presented to a Sandbox operation receiver.

use cma_operation_runner::fenced_timeout::Confirmed;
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

// Rule — Keep the exact reclaimed claim from Applied or Replayed and refuse every other result.
#[cfg_attr(verus_keep_ghost, verus_spec(claim => ensures reclaimed_receiver_rule(confirmation, claim)))]
pub fn reclaimed_receiver<Claim>(confirmation: Confirmed<Claim>) -> Option<Claim> {
    match confirmation {
        Confirmed::Applied(claim) | Confirmed::Replayed(claim) => Some(claim),
        Confirmed::StaleFence | Confirmed::Superseded => None,
    }
}
