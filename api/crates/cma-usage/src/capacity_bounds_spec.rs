verus! {

pub open spec fn capacity_check_rule(
    bounds: CapacityBounds, request: RequestedCapacity, result: Result<(), OutOfBounds>,
) -> bool {
    let cpu_fits = bounds.min_cpu_millis <= request.cpu_millis <= bounds.max_cpu_millis;
    let memory_fits = bounds.min_memory_mib <= request.memory_mib <= bounds.max_memory_mib;
    match result {
        Ok(()) => cpu_fits && memory_fits,
        Err(error) => match error.dimension {
            CapacityDimension::CpuMillis => !cpu_fits
                && error.requested == request.cpu_millis && error.minimum == bounds.min_cpu_millis
                && error.maximum == bounds.max_cpu_millis,
            CapacityDimension::MemoryMib => cpu_fits && !memory_fits
                && error.requested == request.memory_mib && error.minimum == bounds.min_memory_mib
                && error.maximum == bounds.max_memory_mib,
        },
    }
}

}
