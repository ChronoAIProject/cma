//! Match the persisted pool claim guard to its original Create operation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ClaimGuardIdentity<'a> {
    pub operation_id: &'a str,
    pub origin_fence: u64,
    pub runtime_generation: u64,
    pub claim_key: &'a str,
}

/// Rule — Bind the claim key and runtime generation to the exact original operation and originating fence.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures claim_guard_identity_rule(guard, operation, accepted)))]
pub fn claim_guard_matches(
    guard: ClaimGuardIdentity<'_>,
    operation: ClaimGuardIdentity<'_>,
) -> bool {
    guard.operation_id == operation.operation_id
        && guard.origin_fence == operation.origin_fence
        && guard.runtime_generation == operation.runtime_generation
        && guard.claim_key == operation.claim_key
}
