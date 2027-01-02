//! Admission of retained checkout evidence for a numbered startup rollback.

use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_rollback_rules_spec.rs");

/// Match the original checkout refusal, including the 64-digit request identifier.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_checkout_refusal_result(expected, effect, request_digest, detail, result)))]
pub fn startup_checkout_refusal_matches(
    expected: Option<&str>,
    effect: &str,
    request_digest: &[u8],
    detail: &str,
) -> bool {
    if !matches!(expected, Some(key) if key == effect) || request_digest.len() != 64 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= request_digest.len(),
        forall |i: int| 0 <= i < index ==> startup_hex_digit(#[trigger] request_digest@[i]),
        decreases request_digest.len() - index
    ))]
    while index < request_digest.len() {
        let byte = request_digest[index];
        if !(byte.is_ascii_hexdigit()) {
            return false;
        }
        index += 1;
    }
    !detail.is_empty()
}

/// Reuse a checkout refusal only once StartAgent reaches the rollback fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_checkout_lease_result(start_agent, fencing_rollback, result)))]
pub fn startup_checkout_lease_allowed(start_agent: bool, fencing_rollback: bool) -> bool {
    start_agent && fencing_rollback
}

// Rule — The exact StartAgent Open refusal can settle only its numbered operation under the rollback fence.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures startup_worktree_rollback_result(kind, phase, expected_effect, effect_key, request_digest, detail, matches)))]
pub fn startup_worktree_rollback_matches(
    kind: MajorOpKind,
    phase: OpExecPhase,
    expected_effect: &str,
    effect_key: &str,
    request_digest: &[u8],
    detail: &str,
) -> bool {
    startup_checkout_lease_allowed(
        matches!(kind, MajorOpKind::StartAgent),
        matches!(phase, OpExecPhase::FencingRollback),
    ) && startup_checkout_refusal_matches(Some(expected_effect), effect_key, request_digest, detail)
}
