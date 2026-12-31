use cma_operation_runner::shard_lifecycle::{
    lifecycle_generations_match, lifecycle_lane_wake, lifecycle_scope_windows,
    shard_revision_notice, shard_sample_window,
};

#[test]
fn generation_needs_the_same_placement() {
    assert!(lifecycle_generations_match(u64::MAX, u64::MAX));
    assert!(!lifecycle_generations_match(9, 10));
    assert!(!lifecycle_generations_match(10, 9));
}

#[test]
fn both_scope_deadlines_must_be_live() {
    assert!(lifecycle_scope_windows(1, 1));
    assert!(!lifecycle_scope_windows(0, i128::MAX));
    assert!(!lifecycle_scope_windows(i128::MAX, 0));
    assert!(!lifecycle_scope_windows(1, i128::MIN));
}

#[test]
fn only_a_revised_placement_requests_a_lane_readiness_sample() {
    for (revised, requested, expected) in [
        (false, false, false),
        (false, true, false),
        (true, false, false),
        (true, true, true),
    ] {
        assert_eq!(lifecycle_lane_wake(revised, requested), expected);
    }
}

#[test]
fn sample_requires_inclusive_start_and_strict_expiry() {
    assert!(shard_sample_window(0, 1));
    assert!(shard_sample_window(i128::MIN, 1));
    assert!(!shard_sample_window(0, 0));
    assert!(!shard_sample_window(1, 3));
}

#[test]
fn revision_notices_carry_only_the_new_value() {
    assert_eq!(shard_revision_notice(9, 10), Some(10));
    assert_eq!(shard_revision_notice(10, 10), None);
    assert_eq!(shard_revision_notice(u64::MAX, 0), Some(0));
}
