//! Machine Included capacity decisions over pool and release evidence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("machine_capacity_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum MachinePoolObservation<Capacity> {
    LookupFailed,
    Absent,
    Selected { immutable: bool, capacity: Capacity },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum MachinePoolCapacity<Capacity> {
    Refused,
    ReadRelease,
    Selected(Capacity),
}

// Rule — A selected pool is authoritative. Only absence permits a release read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures machine_pool_capacity_result(observation,result)))]
pub fn machine_pool_capacity<Capacity>(
    observation: MachinePoolObservation<Capacity>,
) -> MachinePoolCapacity<Capacity> {
    match observation {
        MachinePoolObservation::Absent => MachinePoolCapacity::ReadRelease,
        MachinePoolObservation::Selected {
            immutable: true,
            capacity,
        } => MachinePoolCapacity::Selected(capacity),
        _ => MachinePoolCapacity::Refused,
    }
}

// Rule — The release may supply the bootstrap capacity only with an immutable
// image for the Machine lane.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures machine_released_capacity_result(immutable,bootstrap,result)))]
pub fn machine_released_capacity<Capacity>(
    immutable: Option<bool>,
    bootstrap: Capacity,
) -> Option<Capacity> {
    if matches!(immutable, Some(true)) {
        Some(bootstrap)
    } else {
        None
    }
}
