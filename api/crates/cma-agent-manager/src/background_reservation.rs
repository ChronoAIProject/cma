//! Capacity checks for a dedicated background lane.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("background_reservation_spec.rs");

// Rule — Reserve a positive, representable permit count and leave at least one shared slot.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures reservation_rule(total, reserved, requested, plan)))]
pub fn reservation_plan(total: usize, reserved: usize, requested: usize) -> Option<(u32, usize)> {
    if reserved >= total {
        return None;
    }
    let shared = total - reserved;
    if requested == 0 || requested >= shared || requested > u32::MAX as usize {
        return None;
    }
    Some((requested as u32, reserved + requested))
}
