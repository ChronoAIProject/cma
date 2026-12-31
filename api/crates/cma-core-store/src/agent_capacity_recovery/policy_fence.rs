//! Exact captured policy fence and share-list limit for recovery.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("policy_fence_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PolicyFence<'a> {
    pub sandbox: &'a str,
    pub created_at: &'a str,
    pub revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures recovery_policy_fence_rule(captured, original, allowed)))]
pub fn recovery_policy_fence_matches(captured: PolicyFence<'_>, original: PolicyFence<'_>) -> bool {
    captured.sandbox == original.sandbox
        && captured.created_at == original.created_at
        && captured.revision == original.revision
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures recovery_share_limit_rule(count, limit, allowed)))]
pub fn recovery_share_count_fits(count: usize, limit: usize) -> bool {
    count <= limit
}
