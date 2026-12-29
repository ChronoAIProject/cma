use vstd::arithmetic::power2::pow2;

verus! {

pub open spec fn elapsed_rule(start: u64, end: u64, result: u64) -> bool {
    if end > start { start as int + result == end } else { result == 0 }
}

pub open spec fn intersection_rule(
    start: u64, end: u64, other_start: u64, other_end: u64, result: (u64, u64),
) -> bool {
    let (from, to) = result;
    &&& from >= start && from >= other_start
    &&& (from == start || from == other_start)
    &&& to >= from
    &&& if from <= end && from <= other_end {
        to <= end && to <= other_end && (to == end || to == other_end)
    } else {
        to == from
    }
}

pub open spec fn resource_time_rule(
    running: bool, cpu: u32, memory: u32, disk: u32, seconds: u64,
    result: Option<(u64, u64, u64, u64)>,
) -> bool {
    let c = cpu as int * seconds;
    let m = memory as int * seconds;
    let d = disk as int * seconds;
    match result {
        Some((uptime, actual_cpu, actual_memory, actual_disk)) =>
            uptime == (if running { seconds } else { 0 })
            && actual_cpu == c && actual_memory == m && actual_disk == d,
        None => c > u64::MAX || m > u64::MAX || d > u64::MAX,
    }
}

pub open spec fn bounded_add_rule(a: u64, b: u64, bound: u64, result: Option<u64>) -> bool {
    match result {
        Some(sum) => sum <= bound && sum as int == a as int + b,
        None => a as int + b > bound,
    }
}

pub open spec fn spend_total_rule(
    spent: u64, reserved: u64, cloud: u64, adjustments: u64, result: Option<u64>,
) -> bool {
    let commitment = spent as int + reserved + cloud + adjustments;
    match result {
        Some(total) => total == commitment && total <= 9_223_372_036_854_775_807,
        None => commitment > 9_223_372_036_854_775_807,
    }
}

pub open spec fn period_rule(start: Option<u64>, end: Option<u64>, result: Option<(u64, u64)>) -> bool {
    match result {
        Some((lower, upper)) => start == Some(lower) && end == Some(upper) && lower < upper,
        None => !(start matches Some(lower) && end matches Some(upper) && lower < upper),
    }
}

pub open spec fn adopt_period_rule(
    stored_start: u64, stored_end: u64, start: u64, end: u64, has_liability: bool, result: Option<u64>
) -> bool {
    match result {
        Some(next_end) => next_end == end && start == stored_start && (has_liability ==> end == stored_end),
        None => start != stored_start || (has_liability && end != stored_end)
    }
}

pub open spec fn spend_levels_rule(
    cap: u64, warning_percent: u8, stop_percent: u8, reserve: u64, lag: u64,
    result: Option<(u64, u64, u64)>
) -> bool {
    let max = u64::MAX as int;
    let warning = cap as int * warning_percent / 100;
    let stop = cap as int * stop_percent / 100;
    let disposable = stop - reserve - lag;
    match result {
        Some((w, s, d)) => w == warning && s == stop && d == disposable && d > 0,
        None => warning > max || stop > max || disposable <= 0,
    }
}

pub open spec fn report_window_rule(start: u64, end: u64, now: u64, result: bool) -> bool {
    result <==> 0 < end as int - start <= 30 * 24 * 60 * 60 && end <= now
}

pub open spec fn bounded_numerator(numerator: u128) -> bool {
    numerator < 38_685_626_227_668_133_590_597_632
}

pub open spec fn round_half_even_rule(numerator: u128, shift: u32, result: Option<u128>) -> bool {
    if shift == 0 {
        result == Some(numerator)
    } else if shift >= 128 {
        result == Some(0)
    } else {
        let unit = pow2(shift as nat) as int;
        let floor = numerator as int / unit;
        let fractional = numerator as int % unit;
        let round_down = fractional < unit / 2 || (fractional == unit / 2 && floor % 2 == 0);
        let nearest = if round_down { floor } else { floor + 1 };
        match result {
            Some(rounded) => rounded == nearest,
            None => nearest > u128::MAX,
        }
    }
}

pub open spec fn cloud_commitment_rule(
    now: u64, observed_at: u64, max_age: u64, units: u64, daily_rate: u64, result: Option<u64>,
) -> bool {
    let age = now as int - observed_at;
    let amount = age * daily_rate;
    let rounded = (amount + 86_399) / 86_400;
    if age < 0 || age > max_age {
        result.is_none()
    } else {
        match result {
            Some(actual) => actual <= 9_223_372_036_854_775_807 && actual == units + rounded,
            None => units + rounded > 9_223_372_036_854_775_807,
        }
    }
}

pub open spec fn spend_gate_rule(
    committed: u64, total: u64, warning: u64, disposable: u64, result: (bool, bool, bool),
) -> bool {
    let (refused, stops, warns) = result;
    &&& (!refused <==> committed < disposable && total <= disposable)
    &&& (!stops <==> committed < disposable)
    &&& (warns <==> committed >= warning && refused || !refused && total >= warning)
}

pub open spec fn spend_refusal_rule(
    spend_stop: bool, unavailable: bool, fresh: bool, operator_open: bool, result: Option<SpendRefusal>,
) -> bool {
    &&& ((result == Some(SpendRefusal::Exhausted)) <==> spend_stop)
    &&& ((result == Some(SpendRefusal::Unavailable)) <==> !spend_stop && unavailable)
    &&& ((result == Some(SpendRefusal::Paused)) <==> !spend_stop && !unavailable && fresh && !operator_open)
    &&& (result.is_none() <==> !spend_stop && !unavailable && (!fresh || operator_open))
}

pub open spec fn byte_budget_rule(remaining: usize, bytes: usize, result: Option<usize>) -> bool {
    match result {
        Some(left) => left as int + bytes == remaining,
        None => bytes > remaining,
    }
}

pub open spec fn minute_cursor_rule(start: u64, end: u64, cursor: u64, result: bool) -> bool {
    result <==> start <= cursor <= end && end as int * 1_000 <= 9_223_372_036_854_775_807
        && (cursor > start && cursor < end ==> cursor % 60 == 0)
}

pub open spec fn aggregate_window_rule(seconds: u64, result: bool) -> bool {
    result <==> seconds <= 24 * 60 * 60
}

pub open spec fn completeness_scope_rule(minute: u64, start: u64, end: u64, result: Result<u64, CompletenessScopeError>) -> bool {
    let minute_end = minute as int + 60_000;
    let in_scope = minute % 60_000 == 0 && minute <= start < end <= minute_end;
    match result {
        Ok(next) => in_scope && next == minute_end && next <= 9_223_372_036_854_775_807,
        Err(CompletenessScopeError::MinuteOverflow) => minute_end > u64::MAX,
        Err(CompletenessScopeError::Scope) => minute_end <= u64::MAX && (!in_scope || minute_end > 9_223_372_036_854_775_807),
    }
}

}
