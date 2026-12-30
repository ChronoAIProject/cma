verus! {

pub open spec fn admits_rule(
    available: DeploymentCapacity, reserved: ReservedCapacity, request: RequestedCapacity, result: bool,
) -> bool {
    result <==> reserved.cpu_millis as int + request.cpu_millis <= available.cpu_millis
        && reserved.memory_mib as int + request.memory_mib <= available.memory_mib
}

pub open spec fn available_rule(
    total: DeploymentCapacity, reserved: ReservedCapacity, result: AvailableCapacity,
) -> bool {
    let cpu = total.cpu_millis as int - reserved.cpu_millis;
    let memory = total.memory_mib as int - reserved.memory_mib;
    result.cpu_millis == if cpu < 0 { 0 } else { cpu }
    && result.memory_mib == if memory < 0 { 0 } else { memory }
}

pub open spec fn include_rule(
    previous: &ReservedCapacity, current: &ReservedCapacity, request: RequestedCapacity,
) -> bool {
    let count = previous.resources as int + 1;
    let cpu = previous.cpu_millis as int + request.cpu_millis;
    let memory = previous.memory_mib as int + request.memory_mib;
    let max = u64::MAX as int;
    current.resources == if count > max { max } else { count }
    && current.cpu_millis == if cpu > max { max } else { cpu }
    && current.memory_mib == if memory > max { max } else { memory }
}

}
