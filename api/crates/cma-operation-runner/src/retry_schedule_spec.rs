verus! {

pub open spec fn retry_has_capacity_result(capacity: usize, enabled: bool) -> bool {
    !enabled <==> capacity == 0
}

pub open spec fn retry_oldest_entry_result(observations: &[i128], result: Option<usize>) -> bool {
    &&& (result is None <==> observations@.len() == 0)
    &&& (result matches Some(index) ==> index < observations@.len()
        && (forall |i: int| 0 <= i < observations@.len() ==>
            observations@[index as int] <= #[trigger] observations@[i])
        && (forall |i: int| 0 <= i < index ==>
            observations@[index as int] < #[trigger] observations@[i]))
}

pub open spec fn retry_duration_parts_result(nanos: u128, result: (u64, u32)) -> bool {
    let whole = nanos / 1_000_000_000u128;
    let fraction = nanos % 1_000_000_000u128;
    &&& (result.0 as u128) == whole % (1u128 << 64)
    &&& (result.1 as u128) == fraction
    &&& result.1 < 1_000_000_000
    &&& (whole <= u64::MAX as u128 ==> result.0 as u128 == whole)
}

pub open spec fn retry_jitter_millis_result(draw: u128, maximum_ms: u128, result: u64) -> bool {
    let low = draw % (1u128 << 64);
    &&& (result as int) == (low as int) % ((maximum_ms as int) + 1)
    &&& result as u128 <= maximum_ms
}

pub open spec fn retry_failure_count_result(previous: u32, result: u32) -> bool {
    &&& previous <= result
    &&& result as int <= previous as int + 1
    &&& (result as int == previous as int + 1 || result == u32::MAX)
}

pub open spec fn retry_backoff_factor_result(failures: u32, result: u32) -> bool {
    let exponent = if failures == 0 { 0u32 } else if failures <= 32 { (failures - 1) as u32 } else { 31u32 };
    &&& result > 0
    &&& (result & ((result - 1) as u32)) == 0
    &&& (result >> exponent) == 1
}

pub open spec fn retry_base_delay_result(initial_ns: u128, maximum_ns: u128, factor: u32, result: u128) -> bool {
    let scaled = initial_ns as int * factor as int;
    &&& result <= maximum_ns
    &&& result as int <= scaled
    &&& (result == maximum_ns || result as int == scaled)
}

pub open spec fn retry_eviction_needed_result(existing: bool, count: usize, capacity: usize, result: bool) -> bool {
    !result <==> existing || capacity == 0 || count < capacity
}

pub open spec fn retry_jitter_budget_result(base_ns: u128, result: u128) -> bool {
    let part = base_ns as int / 10;
    &&& result as int <= part
    &&& result <= 1_000_000_000
    &&& (result as int == part || result == 1_000_000_000)
}

pub open spec fn retry_jittered_delay_result(
    base_ns: u128, maximum_ns: u128, draw_ns: u128, result: u128,
) -> bool {
    let part = base_ns as int / 10;
    let added = if draw_ns as int <= part && draw_ns <= 1_000_000_000 {
        draw_ns as int
    } else if part <= 1_000_000_000 {
        part
    } else {
        1_000_000_000
    };
    let full = base_ns as int + added;
    &&& result <= maximum_ns
    &&& result as int <= full
    &&& (result == maximum_ns || result as int == full)
}

}
