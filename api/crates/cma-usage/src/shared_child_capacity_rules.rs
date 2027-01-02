//! Capacity accounting for a fenced Workspace or Agent admission.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("shared_child_capacity_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_SHARED_CHILDREN: u64 = 16;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ChildCapacityRead {
    Count(u64),
    LegacyReservation,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures child_capacity_read_rule(count, result)))]
pub fn child_capacity_read(count: u64) -> ChildCapacityRead {
    if count > MAX_SHARED_CHILDREN {
        ChildCapacityRead::Count(count)
    } else {
        ChildCapacityRead::LegacyReservation
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures child_capacity_retained_rule(count, reservation, result)))]
pub fn child_capacity_retained(count: u64, reservation: bool) -> Result<u64, ()> {
    if reservation {
        Err(())
    } else {
        Ok(count)
    }
}
