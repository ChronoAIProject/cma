//! Coordinates required for replacement of a retained capacity recovery carrier.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("carrier_replace_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CarrierPosition {
    pub work_revision: u64,
    pub agent_revision: u64,
    pub through_sequence: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures recovery_carrier_replacement_rule(previous, next, allowed)))]
pub fn recovery_carrier_can_replace(previous: CarrierPosition, next: CarrierPosition) -> bool {
    previous.work_revision.checked_add(1) == Some(next.work_revision)
        && previous.agent_revision < next.agent_revision
        && previous.through_sequence <= next.through_sequence
}

/// A replacement keeps the original request and target and moves on by one step.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures recovery_carrier_successor_rule(same_request, same_target, previous, next, allowed)))]
pub fn recovery_carrier_replaces(
    same_request: bool,
    same_target: bool,
    previous: CarrierPosition,
    next: CarrierPosition,
) -> bool {
    same_request && same_target && recovery_carrier_can_replace(previous, next)
}
