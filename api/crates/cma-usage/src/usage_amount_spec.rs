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

}
