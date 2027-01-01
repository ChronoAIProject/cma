//! Cache expiry and pruning rules shared by the two suspension handoffs.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("suspend_handoff_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const HANDOFF_TTL_NS: u128 = 5_000_000_000;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HANDOFF_PRUNE_THRESHOLD: usize = 256;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures suspend_handoff_is_fresh_rule(elapsed_ns, result)))]
pub fn handoff_is_fresh(elapsed_ns: u128) -> bool {
    elapsed_ns < HANDOFF_TTL_NS
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures suspend_handoff_cache_should_prune_rule(entries, result)))]
pub fn handoff_cache_should_prune(entries: usize) -> bool {
    entries >= HANDOFF_PRUNE_THRESHOLD
}
