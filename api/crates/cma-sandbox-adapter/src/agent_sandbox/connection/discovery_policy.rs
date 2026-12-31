#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("discovery_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const DISCOVERY_ATTEMPTS: u32 = 5;

// Rule — A timed-out discovery read can advance only from a numbered attempt before the fifth.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures next_discovery_attempt_rule(timed_out, result)))]
pub fn next_discovery_attempt(timed_out: u32) -> Option<u32> {
    if 1 <= timed_out && timed_out < DISCOVERY_ATTEMPTS {
        Some(timed_out + 1)
    } else {
        None
    }
}
