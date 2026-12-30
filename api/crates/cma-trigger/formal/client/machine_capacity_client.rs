use cma_trigger::machine_capacity_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_machine_pool_authority(capacity: (u32, u32)) {
    let failed = machine_pool_capacity::<(u32, u32)>(MachinePoolObservation::LookupFailed);
    assert(failed is Refused); // checks machine_pool_capacity_result with check_machine_pool_authority in machine_pool_is_authoritative_even_when_its_lookup_or_image_fails
    let absent = machine_pool_capacity::<(u32, u32)>(MachinePoolObservation::Absent);
    assert(absent is ReadRelease);
    let observed = machine_pool_capacity(MachinePoolObservation::Selected { immutable: true, capacity });
    assert(observed == MachinePoolCapacity::Selected(capacity));
    let mutable = machine_pool_capacity(MachinePoolObservation::Selected { immutable: false, capacity });
    assert(mutable is Refused);
}

pub fn check_machine_released_capacity(bootstrap: (u32, u32)) {
    let mutable = machine_released_capacity(Some(false), bootstrap);
    assert(mutable is None); // checks machine_released_capacity_result with check_machine_released_capacity in absent_machine_pool_reads_the_release_once_and_requires_an_immutable_pin
    let absent = machine_released_capacity(None, bootstrap);
    assert(absent is None);
    let pinned = machine_released_capacity(Some(true), bootstrap);
    assert(pinned == Some(bootstrap));
}
}
