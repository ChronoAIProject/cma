use crate::billing_day_rules::billing_day_slice_rule;

verus! {

pub open spec fn retained_billing_interval_rule(
    start: u64, end: u64, allocation: &Allocation, stored: &UsageTotals, result: BillingInterval,
) -> bool {
    let elapsed = end as int - start as int;
    let cpu = allocation.cpu_millis as int * elapsed;
    let memory = allocation.memory_mib as int * elapsed;
    let disk = allocation.disk_gib as int * elapsed;
    let uptime = if allocation.running { elapsed } else { 0 };
    let bounded = cpu <= u64::MAX as int && memory <= u64::MAX as int && disk <= u64::MAX as int;
    let exact = (stored.uptime_seconds as int, stored.cpu_millis_seconds as int,
        stored.memory_mib_seconds as int, stored.disk_gib_seconds as int) == (uptime, cpu, memory, disk);
    &&& ((result is Inverted) == (elapsed < 0))
    &&& ((result is Overflow) == (elapsed >= 0 && !bounded))
    &&& ((result is QuantityMismatch) == (elapsed >= 0 && bounded && !exact))
    &&& ((result is Admitted) == (elapsed >= 0 && bounded && exact))
}

pub open spec fn billing_positive_amount_rule(
    resource: BilledResource, amount: u64, charge: Option<MetricCharge>,
) -> bool {
    &&& (charge.is_some() == (amount > 0))
    &&& (charge matches Some(line) ==> line.resource == resource && line.amount == amount)
}

pub open spec fn billing_metric_order_rule(totals: &UsageTotals, charges: [Option<MetricCharge>; 3]) -> bool {
    &&& billing_positive_amount_rule(BilledResource::Cpu, totals.cpu_millis_seconds, charges@[0])
    &&& billing_positive_amount_rule(BilledResource::Memory, totals.memory_mib_seconds, charges@[1])
    &&& billing_positive_amount_rule(BilledResource::Disk, totals.disk_gib_seconds, charges@[2])
}

pub open spec fn billing_provider_limit_rule(events: usize, allowed: bool) -> bool {
    allowed == (events <= 1_000)
}


pub open spec fn billing_metric_code_rule(resource: BilledResource, code: &str) -> bool {
    code@ == (match resource {
        BilledResource::Cpu => "cma_sandbox_cpu_millis_seconds",
        BilledResource::Memory => "cma_sandbox_memory_mib_seconds",
        BilledResource::Disk => "cma_sandbox_disk_gib_seconds",
    })@
}

pub open spec fn billing_slice_rule(
    from: u64, end: u64, allocation: &Allocation, slice: Result<Option<BillingSlice>, UsageError>,
) -> bool {
    let midnight = (1 + from as int / 86_400) * 86_400;
    let through = if end as int <= midnight { end as int } else { midnight };
    let seconds = through - from as int;
    let cpu = allocation.cpu_millis as int * seconds;
    let memory = allocation.memory_mib as int * seconds;
    let disk = allocation.disk_gib as int * seconds;
    let bounded = cpu <= u64::MAX as int && memory <= u64::MAX as int && disk <= u64::MAX as int;
    &&& ((slice matches Ok(None)) == (from >= end))
    &&& ((slice matches Err(_)) == (from < end && !bounded))
    &&& (slice matches Err(error) ==> error is Overflow)
    &&& (slice matches Ok(Some(plan)) ==> {
        &&& billing_day_slice_rule(from, end, Some(plan.window))
        &&& billing_positive_amount_rule(BilledResource::Cpu, cpu as u64, plan.charges@[0])
        &&& billing_positive_amount_rule(BilledResource::Memory, memory as u64, plan.charges@[1])
        &&& billing_positive_amount_rule(BilledResource::Disk, disk as u64, plan.charges@[2])
    })
}


pub open spec fn billing_interval_error_rule(result: BillingInterval, error: Option<&str>) -> bool {
    let expected = match result {
        BillingInterval::Admitted => None,
        BillingInterval::Inverted => Some("invalid_usage_interval"@),
        BillingInterval::Overflow => Some("usage_overflow"@),
        BillingInterval::QuantityMismatch => Some("usage_quantity_mismatch"@),
    };
    &&& (error.is_none() == expected.is_none())
    &&& (error matches Some(message) ==> expected == Some(message@))
}

}
