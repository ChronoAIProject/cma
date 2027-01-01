use cma_usage::{cold_allocation_rules::*, sandbox_metrics::Range};

#[test]
fn cold_allocation_rule_distinguishes_decline_from_busy() {
    assert!(matches!(
        cold_allocation_admission(
            200,
            Range {
                from: 17,
                to: 86_417
            }
        ),
        ColdAllocationAdmission::Decline
    ));
    assert!(matches!(
        cold_allocation_admission(
            200,
            Range {
                from: 17,
                to: 86_418
            }
        ),
        ColdAllocationAdmission::Prepare
    ));
    assert!(matches!(
        cold_allocation_admission(
            201,
            Range {
                from: 17,
                to: 86_417
            }
        ),
        ColdAllocationAdmission::Busy
    ));
    assert!(matches!(
        cold_allocation_admission(
            0,
            Range {
                from: 17,
                to: 2_592_018
            }
        ),
        ColdAllocationAdmission::Busy
    ));
}

#[test]
fn cold_allocation_rules_preserve_utc_slices_and_zero_second_markers() {
    let slices = cold_allocation_slices(Range {
        from: 86_399,
        to: 172_801,
    });
    assert_eq!(
        slices,
        [
            Range {
                from: 86_399,
                to: 86_400
            },
            Range {
                from: 86_400,
                to: 172_800
            },
            Range {
                from: 172_800,
                to: 172_801
            }
        ]
    );
    assert_eq!(cold_allocation_slice_end(172_800, 172_801), 172_801);
    assert_eq!(cold_allocation_day(86_399), 0);
    assert_eq!(cold_allocation_day(86_400), 86_400);
    assert!(cold_allocation_event(86_400, 86_400, slices[1]));
    assert!(!cold_allocation_event(86_399, 86_400, slices[1]));
    assert!(cold_allocation_event(86_399, 86_401, slices[1]));
    assert!(!cold_allocation_event(172_800, 172_800, slices[1]));
}

#[test]
fn cold_allocation_output_caps_do_not_wrap() {
    assert_eq!(
        cold_allocation_output(ColdAllocationOutput::Expectations, 99_999, 1),
        (100_000, true)
    );
    assert_eq!(
        cold_allocation_output(ColdAllocationOutput::Expectations, 100_000, 1),
        (100_001, false)
    );
    assert_eq!(
        cold_allocation_output(ColdAllocationOutput::Bytes, 67_108_863, 1),
        (67_108_864, true)
    );
    assert_eq!(
        cold_allocation_output(ColdAllocationOutput::Bytes, 67_108_864, 1),
        (67_108_865, false)
    );
    assert_eq!(
        cold_allocation_output(ColdAllocationOutput::Bytes, usize::MAX, 1),
        (usize::MAX, false)
    );
}

#[test]
fn cold_cache_rules_publish_only_missing_prepared_pairs() {
    assert!(matches!(
        cold_allocation_cache_outcome(0, 0, 0),
        ColdAllocationCacheOutcome::Prepared
    ));
    assert!(matches!(
        cold_allocation_cache_outcome(6, 2, 3),
        ColdAllocationCacheOutcome::Reused
    ));
    assert!(matches!(
        cold_allocation_cache_outcome(5, 2, 3),
        ColdAllocationCacheOutcome::Repaired
    ));
    assert!(matches!(
        cold_allocation_cache_outcome(7, 2, 3),
        ColdAllocationCacheOutcome::Repaired
    ));
    assert!(cold_allocation_group_missing(&[true, false]));
    assert!(!cold_allocation_group_missing(&[true, true]));
    assert!(!cold_allocation_group_missing(&[]));
    assert!(matches!(
        cold_allocation_cache_write(Some(25), Some(42)),
        ColdAllocationCacheWrite::Keep
    ));
    assert!(matches!(
        cold_allocation_cache_write(None::<i32>, Some(42)),
        ColdAllocationCacheWrite::Publish(42)
    ));
    assert!(matches!(
        cold_allocation_cache_write(None::<i32>, None::<i32>),
        ColdAllocationCacheWrite::Missing
    ));
}
