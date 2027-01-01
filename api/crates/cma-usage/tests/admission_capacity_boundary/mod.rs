use cma_usage::{
    admission_count_rules::{
        admission_capacity_count, admission_count_bound, admission_read_plan,
        admission_registration_count, admission_retained_count, CapacityRead,
    },
    admission_counts::{AdmissionCapacityCounts, PendingHomesObservation},
};
use serde_json::json;

#[test]
fn advisory_counts_preserve_bound_saturation_and_pending_reservations() {
    assert_eq!(admission_count_bound(0), 1);
    assert_eq!(admission_count_bound(7), 7);
    let below = admission_capacity_count(6, 7);
    assert_eq!(below.observed, 6);
    assert!(!below.saturated);
    assert!(admission_capacity_count(7, 7).saturated);
    let beyond = admission_capacity_count(9, 7);
    assert_eq!(beyond.observed, 9);
    assert!(beyond.saturated);

    let missing = admission_registration_count(None, 7);
    assert_eq!(missing.observed, 0);
    assert!(!missing.saturated);
    let full = admission_registration_count(Some(9), 7);
    assert_eq!(full.observed, 7);
    assert!(full.saturated);

    let partial = admission_retained_count(3, 2, 7);
    assert_eq!(partial.observed, 5);
    assert!(!partial.saturated);
    let overflow = admission_retained_count(u64::MAX, 5, 7);
    assert_eq!(overflow.observed, 7);
    assert!(overflow.saturated);
}

#[test]
fn advisory_read_plan_preserves_the_pending_fence_and_query_order() {
    assert!(matches!(
        admission_read_plan(false, None, None, None),
        [
            CapacityRead::PendingFence,
            CapacityRead::Skip,
            CapacityRead::Skip,
            CapacityRead::Skip,
            CapacityRead::Skip
        ]
    ));
    assert!(matches!(
        admission_read_plan(true, None, None, Some(4)),
        [
            CapacityRead::PendingFence,
            CapacityRead::PendingCensus,
            CapacityRead::Skip,
            CapacityRead::Skip,
            CapacityRead::ActiveSessions(4)
        ]
    ));
    assert!(matches!(
        admission_read_plan(false, Some(2), Some(3), Some(4)),
        [
            CapacityRead::PendingFence,
            CapacityRead::Skip,
            CapacityRead::Registrations(2),
            CapacityRead::RetainedHomes(3),
            CapacityRead::ActiveSessions(4)
        ]
    ));
}

#[test]
fn advisory_counts_keep_the_existing_serialized_observation_shape() {
    let counts = AdmissionCapacityCounts {
        registrations: Some(admission_registration_count(Some(3), 3)),
        pending_launch_homes: 4,
        pending_homes: PendingHomesObservation::Verified {
            expected_pending_launch_homes: 2,
            pending_launch_homes_drift: -2,
        },
        ..AdmissionCapacityCounts::default()
    };
    let expected = json!({
        "registrations": {"observed": 3, "bound": 3, "saturated": true},
        "retained_homes": null,
        "pending_launch_homes": 4,
        "pending_homes": {
            "status": "verified",
            "expected_pending_launch_homes": 2,
            "pending_launch_homes_drift": -2,
        },
        "active_sessions": null,
    });
    assert_eq!(serde_json::to_value(&counts).unwrap(), expected);
    assert_eq!(
        serde_json::from_value::<AdmissionCapacityCounts>(expected).unwrap(),
        counts
    );
    assert_eq!(
        serde_json::to_value(AdmissionCapacityCounts::default()).unwrap()["pending_homes"],
        json!({"status": "disabled"})
    );
}
