#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("pause_fences_spec.rs");

/// Advance both Agent write fences together, in operation and ordinary work order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_fences_result(operation, work, result)))]
pub fn advance_pause_fences(operation: u64, work: u64) -> Option<(u64, u64)> {
    Some((operation.checked_add(1)?, work.checked_add(1)?))
}

#[cfg(test)]
#[test]
fn pause_fence_advancement_keeps_independent_fields_and_refuses_overflow() {
    assert_eq!(advance_pause_fences(8, 23), Some((9, 24)));
    assert_eq!(advance_pause_fences(u64::MAX - 1, 0), Some((u64::MAX, 1)));
    assert_eq!(advance_pause_fences(u64::MAX, 0), None);
    assert_eq!(advance_pause_fences(0, u64::MAX), None);
}
