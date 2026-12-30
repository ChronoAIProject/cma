#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("cleanup_retry_rules_spec.rs");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CleanupIntent {
    Stop,
    Delete,
    Other,
}

// Rule — CLAUDE.md §5, The database is the only authority. Only a matching executing Stop or Delete can publish a retry for the retained Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures numbered_cleanup_rule(state, kind, executing, result)))]
pub fn admits_numbered_cleanup(state: CleanupIntent, kind: CleanupIntent, executing: bool) -> bool {
    executing
        && matches!(
            (state, kind),
            (CleanupIntent::Stop, CleanupIntent::Stop)
                | (CleanupIntent::Delete, CleanupIntent::Delete)
        )
}

// Rule — CLAUDE.md §5, The database is the only authority. A cleanup retry requires a monotone observation and the same positive, currently executing work fence under the claimant's live lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_retry_claim_rule(original, current, holder, claimant, lease_fence, operation_fence, unexpired, result)))]
pub fn allows_cleanup_retry_claim(
    original: (u64, u64),
    current: (u64, u64),
    holder: &str,
    claimant: &str,
    lease_fence: u64,
    operation_fence: u64,
    unexpired: bool,
) -> bool {
    current.0 >= original.0
        && current.1 >= original.1
        && holder == claimant
        && lease_fence != 0
        && lease_fence == operation_fence
        && unexpired
}

// Rule — CLAUDE.md §5, The database is the only authority. Cleanup still owes finality after its operation deadline, up to the absolute lease expiry in representable Unix milliseconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_lease_expiry_rule(lease_until_ms, result)))]
pub fn cleanup_lease_expiry(lease_until_ms: i64) -> Option<u64> {
    if lease_until_ms >= 0 {
        Some(lease_until_ms as u64)
    } else {
        None
    }
}
