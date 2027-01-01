//! Fixed labels for the original bounded inventory observation.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("timing_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const INVENTORY_DEADLINE_NANOS: u64 = 5_000_000_000;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ChildObservation {
    Pending,
    Returned(bool),
    TimedOut,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_child_status_rule(observation, elapsed_nanos, result)))]
pub fn inventory_child_status(observation: ChildObservation, elapsed_nanos: u128) -> &'static str {
    match observation {
        ChildObservation::Pending if elapsed_nanos < INVENTORY_DEADLINE_NANOS as u128 => "cancelled",
        ChildObservation::Pending | ChildObservation::TimedOut => "deadline",
        ChildObservation::Returned(true) => "complete",
        ChildObservation::Returned(false) => "unavailable",
    }
}
