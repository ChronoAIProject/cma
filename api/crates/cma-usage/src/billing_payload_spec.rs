use vstd::prelude::*;

verus! {

pub open spec fn billing_interval_rule(
    start: u64, end: u64, alloc: &Allocation, stored: &UsageTotals, result: Result<(), &'static str>,
) -> bool {
    let elapsed = end as int - start;
    let cpu = alloc.cpu_millis as int * elapsed;
    let memory = alloc.memory_mib as int * elapsed;
    let disk = alloc.disk_gib as int * elapsed;
    let uptime = if alloc.running { elapsed } else { 0 };
    let inverted = elapsed < 0;
    let overflow = cpu > u64::MAX || memory > u64::MAX || disk > u64::MAX;
    let matches = stored.uptime_seconds == uptime && stored.cpu_millis_seconds == cpu
        && stored.memory_mib_seconds == memory && stored.disk_gib_seconds == disk;
    &&& (result == Err("invalid_usage_interval") <==> inverted)
    &&& (result == Err("usage_overflow") <==> !inverted && overflow)
    &&& (result == Err("usage_quantity_mismatch") <==> !inverted && !overflow && !matches)
    &&& (result == Ok(()) <==> !inverted && !overflow && matches)
}

pub open spec fn billable_rule(amount: u64, result: Option<u64>) -> bool {
    match result {
        None => amount == 0,
        Some(billed) => billed > 0 && billed == amount,
    }
}

pub open spec fn billable_amounts_rule(totals: &UsageTotals, result: [Option<u64>; 3]) -> bool {
    &&& billable_rule(totals.cpu_millis_seconds, result@[0])
    &&& billable_rule(totals.memory_mib_seconds, result@[1])
    &&& billable_rule(totals.disk_gib_seconds, result@[2])
}

pub open spec fn midnight_distance_rule(start: u64, seconds: u64) -> bool {
    let boundary = start as int + seconds;
    0 < seconds <= 86_400 && boundary % 86_400 == 0
}

pub open spec fn provider_count_rule(count: usize, result: bool) -> bool {
    result <==> count <= 1_000
}

pub open spec fn interval_elapsed_rule(start: u64, end: u64, result: Option<u64>) -> bool {
    match result {
        Some(seconds) => start <= end && end as int == start as int + seconds,
        None => end < start,
    }
}

pub proof fn reaches_next_midnight(start: int)
    ensures (start + 86_400 - start % 86_400) % 86_400 == 0,
{
    vstd::arithmetic::div_mod::lemma_fundamental_div_mod(start, 86_400);
    assert(start + 86_400 - start % 86_400 == (start / 86_400 + 1) * 86_400);
    vstd::arithmetic::div_mod::lemma_mod_multiples_basic(start / 86_400 + 1, 86_400);
}

}
