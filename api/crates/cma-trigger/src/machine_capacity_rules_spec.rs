verus! {

pub open spec fn machine_pool_capacity_result<Capacity>(
    observation: MachinePoolObservation<Capacity>, result: MachinePoolCapacity<Capacity>,
) -> bool {
    match result {
        MachinePoolCapacity::ReadRelease => observation is Absent,
        MachinePoolCapacity::Selected(selected) => match observation {
            MachinePoolObservation::Selected { immutable, capacity } => immutable && selected == capacity,
            _ => false,
        },
        MachinePoolCapacity::Refused => match observation {
            MachinePoolObservation::LookupFailed => true,
            MachinePoolObservation::Selected { immutable, .. } => !immutable,
            _ => false,
        },
    }
}

pub open spec fn machine_released_capacity_result<Capacity>(
    immutable: Option<bool>, bootstrap: Capacity, result: Option<Capacity>,
) -> bool {
    &&& (result is None) == (immutable != Some(true))
    &&& (result is Some) ==> result == Some(bootstrap)
}
}
