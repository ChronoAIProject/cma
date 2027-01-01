use cma_operation_runner::retry_schedule::{
    retry_backoff_factor, retry_base_delay_ns, retry_eviction_needed, retry_failure_count,
    retry_jitter_budget_ns, retry_jittered_delay_ns,
};

#[test]
fn backoff_doubles_until_the_factor_limit() {
    for (count, factor) in [
        (0, 1),
        (1, 1),
        (2, 2),
        (31, 1_073_741_824),
        (32, 2_147_483_648),
        (33, 2_147_483_648),
        (u32::MAX, 2_147_483_648),
    ] {
        assert_eq!(retry_backoff_factor(count), factor);
    }
}

#[test]
fn base_delay_scales_and_caps_without_overflow() {
    assert_eq!(retry_base_delay_ns(3_000, 60_000, 4), 12_000);
    assert_eq!(retry_base_delay_ns(3_000, 60_000, 32), 60_000);
    assert_eq!(retry_base_delay_ns(u128::MAX, u128::MAX, 2), u128::MAX);
    assert_eq!(retry_base_delay_ns(u128::MAX, 17, 0), 0);
}

#[test]
fn retry_count_saturates_at_the_last_attempt() {
    assert_eq!(retry_failure_count(0), 1);
    assert_eq!(retry_failure_count(u32::MAX - 1), u32::MAX);
    assert_eq!(retry_failure_count(u32::MAX), u32::MAX);
}

#[test]
fn eviction_only_opens_at_enabled_capacity_for_a_missing_key() {
    assert!(!retry_eviction_needed(false, 0, 0));
    assert!(!retry_eviction_needed(false, 2, 3));
    assert!(retry_eviction_needed(false, 3, 3));
    assert!(retry_eviction_needed(false, 4, 3));
    assert!(!retry_eviction_needed(true, 3, 3));
}

#[test]
fn jitter_is_bounded_by_one_tenth_and_one_second() {
    assert_eq!(retry_jitter_budget_ns(9), 0);
    assert_eq!(retry_jitter_budget_ns(19), 1);
    assert_eq!(retry_jitter_budget_ns(9_999_999_999), 999_999_999);
    assert_eq!(retry_jitter_budget_ns(u128::MAX), 1_000_000_000);
}

#[test]
fn delay_caps_the_draw_and_the_full_budget() {
    assert_eq!(retry_jittered_delay_ns(1_000, 1_070, 60), 1_060);
    assert_eq!(retry_jittered_delay_ns(1_000, 1_070, 200), 1_070);
    assert_eq!(retry_jittered_delay_ns(1_000, 2_000, 200), 1_100);
    assert_eq!(retry_jittered_delay_ns(1_000, 900, 0), 900);
    assert_eq!(retry_jittered_delay_ns(u128::MAX, u128::MAX, 1), u128::MAX);
}

#[test]
fn bounded_duration_preserves_seconds_and_fraction() {
    use cma_operation_runner::retry_schedule::retry_duration_parts;
    use std::time::Duration;

    for (nanos, expected) in [
        (0, (0, 0)),
        (999_999_999, (0, 999_999_999)),
        (1_000_000_001, (1, 1)),
        (Duration::MAX.as_nanos(), (u64::MAX, 999_999_999)),
        (Duration::MAX.as_nanos() + 1, (0, 0)),
    ] {
        assert_eq!(retry_duration_parts(nanos), expected);
    }
}

#[test]
fn jitter_draw_uses_low_bits_and_inclusive_budget() {
    use cma_operation_runner::retry_schedule::retry_jitter_millis;

    assert_eq!(retry_jitter_millis((1u128 << 64) + 4, 4), 4);
    assert_eq!(retry_jitter_millis((1u128 << 64) + 5, 4), 0);
    assert_eq!(retry_jitter_millis(u128::MAX, 0), 0);
    assert_eq!(retry_jitter_millis(1_000, 1_000), 1_000);
}

#[test]
fn eviction_uses_first_earliest_observation() {
    use cma_operation_runner::retry_schedule::retry_oldest_entry;

    assert_eq!(retry_oldest_entry(&[]), None);
    assert_eq!(retry_oldest_entry(&[5, 1, 1, 3]), Some(1));
    assert_eq!(retry_oldest_entry(&[5, 1, 0, -1]), Some(3));
    assert_eq!(retry_oldest_entry(&[1, 1, 1]), Some(0));
}
