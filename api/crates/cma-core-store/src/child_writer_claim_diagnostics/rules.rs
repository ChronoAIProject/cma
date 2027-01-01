//! Keep the exact history of contention in the existing writer-claim loop.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

use crate::conversation_interrupt_timing::rules::write_conflict;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures parent_contention_rule(previous, phase, code, result)))]
pub fn remains_parent_write_conflict(previous: bool, phase: &str, code: Option<i32>) -> bool {
    previous && phase == "parent_fence" && write_conflict(code)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_elapsed_rule(millis, result)))]
pub fn claim_elapsed_millis(millis: u128) -> u64 {
    (millis % (u64::MAX as u128 + 1)) as u64
}
