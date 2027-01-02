use cma_operation_runner::fenced_timeout::provision_funding_identity_rules::{
    provision_funding_generation, provision_funding_maximum, provision_funding_owner,
    provision_funding_reservation, provision_funding_runtime, provision_funding_runtime_receipt,
    provision_funding_source, FundingMaximum, FundingOperationSource, FundingReservationIdentity,
    FundingReservationSource, FundingRuntimeIdentity,
};

#[test]
fn funding_source_keeps_the_lease_or_the_initial_marker() {
    assert_eq!(
        provision_funding_source("sandbox", None),
        FundingOperationSource::Initial("sandbox", 1)
    );
    assert_ne!(
        provision_funding_source("sandbox", None),
        FundingOperationSource::Initial("sandbox", 2)
    );
    assert_eq!(
        provision_funding_source("sandbox", Some(("operation", 9))),
        FundingOperationSource::Lease("operation", 9)
    );
    assert_ne!(
        provision_funding_source("sandbox", Some(("operation", 9))),
        FundingOperationSource::Lease("other", 9)
    );
    assert_ne!(
        provision_funding_source("sandbox", Some(("operation", 9))),
        FundingOperationSource::Initial("sandbox", 1)
    );
    assert_eq!(
        provision_funding_source("sandbox", Some(("operation", 1))),
        FundingOperationSource::Lease("operation", 1)
    );
}

#[test]
fn funding_maximum_keeps_compute_and_optional_home_capacity() {
    assert_eq!(
        provision_funding_maximum(10, 20, None),
        FundingMaximum {
            running: true,
            cpu_millis: 10,
            memory_mib: 20,
            disk_gib: 0,
        }
    );
    assert_eq!(
        provision_funding_maximum(10, 20, Some(64)),
        FundingMaximum {
            running: true,
            cpu_millis: 10,
            memory_mib: 20,
            disk_gib: 64,
        }
    );
    assert_eq!(
        provision_funding_maximum(11, 21, Some(0)),
        FundingMaximum {
            running: true,
            cpu_millis: 11,
            memory_mib: 21,
            disk_gib: 0,
        }
    );
}

#[test]
fn funding_generation_prefers_the_pinned_value_then_the_bound_value_then_the_high_water() {
    assert_eq!(provision_funding_generation(Some(7), Some(4), 9), 7);
    assert_eq!(provision_funding_generation(None, Some(4), 9), 4);
    assert_eq!(provision_funding_generation(None, None, 9), 9);
    assert_eq!(provision_funding_generation(None, None, 1), 1);
    assert_eq!(provision_funding_generation(None, None, 0), 1);
}

#[test]
fn funding_reservation_advances_the_slot_or_keeps_the_funding_operation() {
    assert_eq!(
        provision_funding_reservation(FundingReservationSource {
            slot: u64::MAX,
            funding_operation: "funding",
            source_operation: "operation",
            source_fence: Some(4),
        }),
        None
    );
    assert_eq!(
        provision_funding_reservation(FundingReservationSource {
            slot: 7,
            funding_operation: "funding",
            source_operation: "operation",
            source_fence: Some(4),
        }),
        Some(FundingReservationIdentity {
            slot: 8,
            operation: "operation",
            fence: 4,
        })
    );
    assert_eq!(
        provision_funding_reservation(FundingReservationSource {
            slot: 7,
            funding_operation: "funding",
            source_operation: "operation",
            source_fence: None,
        }),
        Some(FundingReservationIdentity {
            slot: 8,
            operation: "funding",
            fence: 1,
        })
    );
}

#[test]
fn funding_owner_requires_the_same_owner_and_sandbox() {
    assert!(provision_funding_owner(
        ("owner", "owner"),
        ("sandbox", "sandbox")
    ));
    assert!(!provision_funding_owner(
        ("owner", "other"),
        ("sandbox", "sandbox")
    ));
    assert!(!provision_funding_owner(
        ("owner", "owner"),
        ("sandbox", "other")
    ));
}

#[test]
fn funding_runtime_accepts_the_saved_generation_and_its_binding() {
    assert!(provision_funding_runtime(7, 7, None, false));
    assert!(provision_funding_runtime(7, 7, Some(Some(7)), true));
    assert!(!provision_funding_runtime(7, 7, Some(Some(6)), false));
    assert!(provision_funding_runtime(7, 7, Some(None), false));
    assert!(!provision_funding_runtime(7, 7, Some(None), true));
    assert!(!provision_funding_runtime(7, 8, None, false));
}

#[test]
fn funding_runtime_receipt_returns_the_cutoff_only_for_the_same_identity() {
    let expected = FundingRuntimeIdentity {
        sandbox: "sandbox",
        owner: "owner",
        generation: 7,
    };
    let actual = FundingRuntimeIdentity {
        sandbox: "sandbox",
        owner: "owner",
        generation: 7,
    };
    assert_eq!(
        provision_funding_runtime_receipt(expected, actual, 30),
        Some(30)
    );
    let foreign = FundingRuntimeIdentity {
        sandbox: "other",
        owner: "owner",
        generation: 7,
    };
    assert_eq!(
        provision_funding_runtime_receipt(
            FundingRuntimeIdentity {
                sandbox: "sandbox",
                owner: "owner",
                generation: 7
            },
            foreign,
            30,
        ),
        None
    );
}
