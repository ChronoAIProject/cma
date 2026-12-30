use cma_operation_runner::retry_schedule::*;

verus! {

pub fn check_retry_failure_count(previous: u32) {
    let first = retry_failure_count(0);
    assert(first == 1); // checks retry_failure_count_result with check_retry_failure_count in retry_schedule::retry_count_saturates_at_the_last_attempt
    let limit = retry_failure_count(u32::MAX);
    assert(limit == u32::MAX);
    let next = retry_failure_count(previous);
    assert(previous < u32::MAX ==> next as int - previous as int == 1);
    assert(next >= previous);
}

pub fn check_retry_backoff_factor(failures: u32) {
    let second = retry_backoff_factor(2);
    assert((second >> 1) == 1 && (second & ((second - 1) as u32)) == 0 ==> second == 2) by (bit_vector);
    assert(second == 2); // checks retry_backoff_factor_result with check_retry_backoff_factor in retry_schedule::backoff_doubles_until_the_factor_limit
    let first = retry_backoff_factor(1);
    assert((first >> 0) == first) by (bit_vector);
    assert(first == 1);
    let limited = retry_backoff_factor(u32::MAX);
    assert((limited >> 31) == 1 && (limited & ((limited - 1) as u32)) == 0 ==> limited == 2_147_483_648) by (bit_vector);
    assert(limited == 2_147_483_648);
    let factor = retry_backoff_factor(failures);
    assert(factor > 0);
}

pub fn check_retry_base_delay(initial_ns: u128, maximum_ns: u128, factor: u32) {
    let early = retry_base_delay_ns(3_000, 60_000, 4);
    assert(early == 12_000); // checks retry_base_delay_result with check_retry_base_delay in retry_schedule::base_delay_scales_and_caps_without_overflow
    let capped = retry_base_delay_ns(3_000, 60_000, 32);
    assert(capped == 60_000);
    let overflow = retry_base_delay_ns(u128::MAX, u128::MAX, 2);
    assert(overflow == u128::MAX);
    let delay = retry_base_delay_ns(initial_ns, maximum_ns, factor);
    assert(delay <= maximum_ns);
}

pub fn check_retry_eviction_needed(existing: bool, count: usize, capacity: usize) {
    let exact = retry_eviction_needed(false, 3, 3);
    assert(exact); // checks retry_eviction_needed_result with check_retry_eviction_needed in retry_schedule::eviction_only_opens_at_enabled_capacity_for_a_missing_key
    let already_present = retry_eviction_needed(true, 3, 3);
    assert(!already_present);
    let disabled = retry_eviction_needed(false, 0, 0);
    assert(!disabled);
    let eviction = retry_eviction_needed(existing, count, capacity);
    assert(eviction ==> !existing && 0 < capacity && capacity <= count);
    assert(!existing && 0 < capacity && capacity <= count ==> eviction);
}

pub fn check_retry_jitter_budget(base_ns: u128) {
    let small = retry_jitter_budget_ns(19);
    assert(small == 1); // checks retry_jitter_budget_result with check_retry_jitter_budget in retry_schedule::jitter_is_bounded_by_one_tenth_and_one_second
    let capped = retry_jitter_budget_ns(60_000_000_000);
    assert(capped == 1_000_000_000);
    let allowance = retry_jitter_budget_ns(base_ns);
    assert(allowance <= 1_000_000_000 && 10 * allowance as int <= base_ns as int);
}

pub fn check_retry_jittered_delay(base_ns: u128, maximum_ns: u128, draw_ns: u128) {
    let capped = retry_jittered_delay_ns(1_000, 1_070, 60);
    assert(capped == 1_060); // checks retry_jittered_delay_result with check_retry_jittered_delay in retry_schedule::delay_caps_the_draw_and_the_full_budget
    let limited = retry_jittered_delay_ns(1_000, 1_070, 200);
    assert(limited == 1_070);
    let overflowing = retry_jittered_delay_ns(u128::MAX, u128::MAX, 1);
    assert(overflowing == u128::MAX);
    let delay = retry_jittered_delay_ns(base_ns, maximum_ns, draw_ns);
    assert(delay <= maximum_ns);
    assert(delay as int <= base_ns as int + draw_ns as int);
}

}
