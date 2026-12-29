//! Integer rules shared by the usage ledger, reports and spend accounting.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const OBSERVATION_DAY_SECONDS: u128 = 86_400;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const SAFE_SPEND: u64 = i64::MAX as u64;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures elapsed_rule(start, end, result)))]
pub fn elapsed(start: u64, end: u64) -> u64 {
    end.saturating_sub(start)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures intersection_rule(start, end, other_start, other_end, result)))]
pub fn intersection(start: u64, end: u64, other_start: u64, other_end: u64) -> (u64, u64) {
    let from = start.max(other_start);
    (from, end.min(other_end).max(from))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures resource_time_rule(running, cpu, memory, disk, seconds, result)))]
pub fn resource_time(
    running: bool,
    cpu: u32,
    memory: u32,
    disk: u32,
    seconds: u64,
) -> Option<(u64, u64, u64, u64)> {
    let cpu = u64::from(cpu).checked_mul(seconds)?;
    let memory = u64::from(memory).checked_mul(seconds)?;
    let disk = u64::from(disk).checked_mul(seconds)?;
    Some((if running { seconds } else { 0 }, cpu, memory, disk))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bounded_add_rule(a, b, bound, result)))]
pub fn bounded_add(a: u64, b: u64, bound: u64) -> Option<u64> {
    let sum = a.checked_add(b)?;
    if sum <= bound {
        Some(sum)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures spend_total_rule(spent, reserved, cloud, adjustments, result)))]
pub fn spend_total(spent: u64, reserved: u64, cloud: u64, adjustments: u64) -> Option<u64> {
    let subtotal = spent.checked_add(reserved)?.checked_add(cloud)?;
    bounded_add(subtotal, adjustments, SAFE_SPEND)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures period_rule(start, end, result)))]
pub fn period(start: Option<u64>, end: Option<u64>) -> Option<(u64, u64)> {
    let start = start?;
    let end = end?;
    if start < end {
        Some((start, end))
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RETENTION_SECONDS: u64 = 30 * 86_400;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adopt_period_rule(stored_start, stored_end, start, end, has_liability, result)))]
pub fn adopt_period(
    stored_start: u64,
    stored_end: u64,
    start: u64,
    end: u64,
    has_liability: bool,
) -> Option<u64> {
    if start != stored_start || (end != stored_end && has_liability) {
        None
    } else {
        Some(end)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures spend_levels_rule(cap, warning_percent, stop_percent, reserve, lag, result)))]
pub fn spend_levels(
    cap: u64,
    warning_percent: u8,
    stop_percent: u8,
    reserve: u64,
    lag: u64,
) -> Option<(u64, u64, u64)> {
    #[cfg(verus_keep_ghost)]
    proof! {
        assert((cap as int) * (stop_percent as int) <= u128::MAX
            && (cap as int) * (warning_percent as int) <= u128::MAX) by (nonlinear_arith)
            requires 0 <= cap <= u64::MAX,
                0 <= stop_percent <= u8::MAX, 0 <= warning_percent <= u8::MAX;
    }
    let stop = u128::from(cap) * u128::from(stop_percent) / 100;
    if stop > u128::from(u64::MAX) {
        return None;
    }
    let stop = stop as u64;
    let protected = reserve.checked_add(lag)?;
    let disposable = stop.checked_sub(protected)?;
    if disposable == 0 {
        return None;
    }
    let warning = u128::from(cap) * u128::from(warning_percent) / 100;
    if warning > u128::from(u64::MAX) {
        return None;
    }
    Some((warning as u64, stop, disposable))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures report_window_rule(start, end, now, result)))]
pub fn report_window(start: u64, end: u64, now: u64) -> bool {
    start < end && end <= now && end - start <= RETENTION_SECONDS
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires bounded_numerator(numerator)
    ensures round_half_even_rule(numerator, shift, result)
))]
pub fn round_half_even(numerator: u128, shift: u32) -> Option<u128> {
    if shift == 0 {
        return Some(numerator);
    }
    // The caller only uses this path with at most an 85-bit numerator.
    if shift >= 128 {
        return Some(0);
    }
    let denominator = 1_u128 << shift;
    #[cfg(verus_keep_ghost)]
    proof! {
        vstd::bits::lemma_u128_pow2_no_overflow(shift as nat);
        vstd::bits::lemma_u128_shl_is_mul(1, shift as u128);
        assert(denominator as int > 0);
    }
    let integer = numerator >> shift;
    let remainder = numerator & (denominator - 1);
    let half = denominator >> 1;
    #[cfg(verus_keep_ghost)]
    proof! {
        vstd::bits::lemma_u128_shr_is_div(numerator, shift as u128);
        vstd::bits::lemma_u128_low_bits_mask_is_mod(numerator, shift as nat);
        vstd::arithmetic::power2::lemma_pow2_unfold(shift as nat);
        vstd::bits::lemma_u128_shr_is_div(denominator, 1);
        vstd::arithmetic::power2::lemma2_to64();
    }
    if remainder > half || (remainder == half && integer % 2 == 1) {
        integer.checked_add(1)
    } else {
        Some(integer)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cloud_commitment_rule(now, observed_at, max_age, units, daily_rate, result)))]
pub fn cloud_commitment(
    now: u64,
    observed_at: u64,
    max_age: u64,
    units: u64,
    daily_rate: u64,
) -> Option<u64> {
    let age = now.checked_sub(observed_at)?;
    if age > max_age {
        return None;
    }
    #[cfg(verus_keep_ghost)]
    proof! {
        assert((age as int) * (daily_rate as int) <= u128::MAX) by (nonlinear_arith)
            requires 0 <= age <= u64::MAX, 0 <= daily_rate <= u64::MAX;
    }
    let numerator = u128::from(age) * u128::from(daily_rate);
    let up = if numerator % OBSERVATION_DAY_SECONDS == 0 {
        0
    } else {
        1
    };
    let projected = numerator / OBSERVATION_DAY_SECONDS + up;
    if projected > u128::from(SAFE_SPEND) {
        return None;
    }
    bounded_add(units, projected as u64, SAFE_SPEND)
}

/// Return refusal, stop at actual spend, and warning at the applicable spend.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures spend_gate_rule(committed, total, warning, disposable, result)))]
pub fn spend_gate(committed: u64, total: u64, warning: u64, disposable: u64) -> (bool, bool, bool) {
    let stop = committed >= disposable;
    let refuse = stop || total > disposable;
    let warning = if refuse {
        committed >= warning
    } else {
        total >= warning
    };
    (refuse, stop, warning)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SpendRefusal {
    Exhausted,
    Unavailable,
    Paused,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures spend_refusal_rule(spend_stop, unavailable, fresh, operator_open, result)))]
pub fn spend_refusal(
    spend_stop: bool,
    unavailable: bool,
    fresh: bool,
    operator_open: bool,
) -> Option<SpendRefusal> {
    if spend_stop {
        Some(SpendRefusal::Exhausted)
    } else if unavailable {
        Some(SpendRefusal::Unavailable)
    } else if fresh && !operator_open {
        Some(SpendRefusal::Paused)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures byte_budget_rule(remaining, bytes, result)))]
pub fn debit_bytes(remaining: usize, bytes: usize) -> Option<usize> {
    remaining.checked_sub(bytes)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures minute_cursor_rule(start, end, cursor, result)))]
pub fn minute_cursor(start: u64, end: u64, cursor: u64) -> bool {
    start <= end
        && end <= i64::MAX as u64 / 1_000
        && start <= cursor
        && cursor <= end
        && (cursor == start || cursor == end || cursor.is_multiple_of(60))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_AGGREGATE_SECONDS: u64 = 86_400;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures aggregate_window_rule(seconds, result)))]
pub fn aggregate_window(seconds: u64) -> bool {
    seconds <= MAX_AGGREGATE_SECONDS
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CompletenessScopeError {
    MinuteOverflow,
    Scope,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures completeness_scope_rule(minute, start, end, result)))]
pub fn completeness_scope(
    minute: u64,
    start: u64,
    end: u64,
) -> Result<u64, CompletenessScopeError> {
    let Some(minute_end) = minute.checked_add(60_000) else {
        return Err(CompletenessScopeError::MinuteOverflow);
    };
    if minute_end > SAFE_SPEND
        || !minute.is_multiple_of(60_000)
        || minute > start
        || end > minute_end
        || start >= end
    {
        Err(CompletenessScopeError::Scope)
    } else {
        Ok(minute_end)
    }
}
