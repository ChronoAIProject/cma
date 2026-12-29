verus! {

pub open spec fn allocated_usage_rule(
    allocation: &Allocation, seconds: u64, result: Result<UsageTotals, UsageError>,
) -> bool {
    let cpu = allocation.cpu_millis as int * seconds;
    let memory = allocation.memory_mib as int * seconds;
    let disk = allocation.disk_gib as int * seconds;
    match result {
        Ok(totals) =>
            totals.uptime_seconds == (if allocation.running { seconds } else { 0 })
                && totals.cpu_millis_seconds == cpu
                && totals.memory_mib_seconds == memory
                && totals.disk_gib_seconds == disk,
        Err(error) => error == UsageError::Overflow
            && (cpu > u64::MAX || memory > u64::MAX || disk > u64::MAX),
    }
}

pub open spec fn totals_add_rule(
    left: &UsageTotals, right: &UsageTotals, result: Result<UsageTotals, UsageError>,
) -> bool {
    let uptime = left.uptime_seconds as int + right.uptime_seconds;
    let cpu = left.cpu_millis_seconds as int + right.cpu_millis_seconds;
    let memory = left.memory_mib_seconds as int + right.memory_mib_seconds;
    let disk = left.disk_gib_seconds as int + right.disk_gib_seconds;
    match result {
        Ok(totals) => totals.uptime_seconds == uptime && totals.cpu_millis_seconds == cpu
            && totals.memory_mib_seconds == memory && totals.disk_gib_seconds == disk,
        Err(error) => error == UsageError::Overflow
            && (uptime > u64::MAX || cpu > u64::MAX || memory > u64::MAX || disk > u64::MAX),
    }
}


pub open spec fn observed_allocation_rule(
    terminal: bool, has_runtime: bool, cpu_millis: u32, memory_mib: u32,
    home: Option<HomeObservation>, allocation: &Allocation,
) -> bool {
    &&& (allocation.running <==> has_runtime && !terminal)
    &&& allocation.cpu_millis == if allocation.running { cpu_millis } else { 0 }
    &&& allocation.memory_mib == if allocation.running { memory_mib } else { 0 }
    &&& allocation.disk_gib == match home {
        Some(home) => if home.has_receipt && !home.released { home.capacity_gib } else { 0 },
        None => 0,
    }
}

pub open spec fn usage_within_rule(
    allocation: &Allocation, stored: Range, query: Range, result: Result<UsageTotals, UsageError>,
) -> bool {
    let left = if stored.from > query.from { stored.from } else { query.from };
    let right = if stored.to < query.to { stored.to } else { query.to };
    let seconds = if right < left { 0 } else { (right - left) as u64 };
    if query.from > query.to {
        result == Err(UsageError::InvalidTime)
    } else {
        allocated_usage_rule(allocation, seconds, result)
    }
}


}
