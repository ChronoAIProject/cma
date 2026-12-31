#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("tool_confirmation_policy_spec.rs");

// Rule — Delay only the second and third confirmation attempts.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures tool_confirmation_delay_rule(attempt, result)))]
pub fn tool_confirmation_delay_ms(attempt: usize) -> Option<u64> {
    match attempt {
        1 => Some(50),
        2 => Some(100),
        _ => None,
    }
}

// Rule — Only the actual temporary refusal and a remaining attempt may retry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures tool_confirmation_retry_rule(attempt, unavailable, result)))]
pub fn tool_confirmation_retry(attempt: usize, unavailable: bool) -> bool {
    unavailable && attempt < 2
}
