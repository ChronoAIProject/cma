#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("fence_spec.rs");

/// Keep the recorded operation fence or advance to the higher observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hydrated_fence_rule(recorded, observed, result)))]
pub fn hydrated_operation_fence(recorded: u64, observed: u64) -> u64 {
    if recorded < observed {
        observed
    } else {
        recorded
    }
}

/// Choose the smallest usable fence without crossing the signed storage boundary.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures work_control_fence_rule(operation, next_work, successor, result)))]
pub fn work_control_fence(operation: u64, next_work: u64, successor: u64) -> Option<u64> {
    let floor = if operation < i64::MAX as u64 {
        operation + 1
    } else {
        return None;
    };
    let fence = hydrated_operation_fence(hydrated_operation_fence(successor, floor), next_work);
    if next_work == 0 || fence >= i64::MAX as u64 {
        return None;
    }
    Some(fence)
}
