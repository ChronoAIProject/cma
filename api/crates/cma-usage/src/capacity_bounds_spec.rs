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

pub open spec fn capacity_request_rule(cpu: u32, memory: u32, result: Option<RequestedCapacity>) -> bool {
    result == if 1 <= cpu && 1 <= memory {
        Some(RequestedCapacity { cpu_millis: cpu, memory_mib: memory })
    } else { None }
}

pub open spec fn capacity_bounds_rule(
    min_cpu: u32, max_cpu: u32, min_memory: u32, max_memory: u32, result: Option<CapacityBounds>,
) -> bool {
    result == if 1 <= min_cpu <= max_cpu && 1 <= min_memory <= max_memory {
        Some(CapacityBounds {
            min_cpu_millis: min_cpu, max_cpu_millis: max_cpu,
            min_memory_mib: min_memory, max_memory_mib: max_memory,
        })
    } else { None }
}

pub open spec fn new_request_rule(
    cpu: u32, memory: u32, result: Result<RequestedCapacity, cma_types::CoreError>,
) -> bool {
    match result {
        Ok(request) => capacity_request_rule(cpu, memory, Some(request)),
        Err(cma_types::CoreError::InvalidRequest(message)) =>
            capacity_request_rule(cpu, memory, None)
                && message@ == "resource capacity must have non-zero CPU and memory"@,
        _ => false,
    }
}

pub open spec fn new_bounds_rule(
    min_cpu: u32, max_cpu: u32, min_memory: u32, max_memory: u32, result: Result<CapacityBounds, cma_types::CoreError>,
) -> bool {
    match result {
        Ok(bounds) => capacity_bounds_rule(min_cpu, max_cpu, min_memory, max_memory, Some(bounds)),
        Err(cma_types::CoreError::InvalidRequest(message)) =>
            capacity_bounds_rule(min_cpu, max_cpu, min_memory, max_memory, None)
                && message@ == "capacity bounds require ordered, non-zero CPU and memory limits"@,
        _ => false,
    }
}

}
