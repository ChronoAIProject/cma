#[cfg(feature = "reporting")]
use cma_types::StoreError;
#[cfg(feature = "reporting")]
use cma_usage::launch_home;
#[cfg(feature = "reporting")]
use mongodb::bson::{doc, Bson, Document};

#[cfg(feature = "reporting")]
#[test]
fn pending_home_count_accepts_legacy_zero_and_rejects_corrupt_fences() {
    let pending_homes = |document: Option<&Document>| launch_home::pending_homes(document, 1);
    assert_eq!(pending_homes(None).unwrap(), 0);
    assert_eq!(
        pending_homes(Some(&doc! {"document_schema_version": 1_i64})).unwrap(),
        0
    );
    for count in [Bson::Int32(2), Bson::Int64(2)] {
        assert_eq!(
            pending_homes(Some(
                &doc! {"document_schema_version": 1_i64, "pending_launch_homes": count}
            ))
            .unwrap(),
            2
        );
    }
    for row in [
        doc! {"document_schema_version": 2_i64, "pending_launch_homes": 1_i64},
        doc! {"document_schema_version": 1_i64, "pending_launch_homes": -1_i64},
        doc! {"document_schema_version": 1_i64, "pending_launch_homes": "2"},
    ] {
        assert!(matches!(
            pending_homes(Some(&row)),
            Err(StoreError::Malformed(_))
        ));
    }
}

use cma_usage::fresh_admission_rules::FreshHomeCapacity;
use cma_usage::home_room_rules::HomeActivation;
use cma_usage::launch_home_rules::*;

#[cfg(feature = "reporting")]
#[test]
fn reservation_keys_keep_the_existing_bson() {
    assert_eq!(
        launch_home::receipt_key("example"),
        doc! {"_id": {"scope": "launch_home_capacity", "launch": "example"}}
    );
    assert_eq!(
        launch_home::fence_key(),
        doc! {"_id": {"scope": "global_sandbox_capacity"}}
    );
}

#[test]
fn new_and_reused_receipts_keep_distinct_states() {
    let bounded = FreshHomeCapacity::Bounded {
        limit: 4,
        reserve: 2,
    };
    assert!(matches!(
        launch_home_reservation::<()>(bounded, HomeActivation::Readable(true), false),
        LaunchHomeReservation::NewReceipt {
            limit: 4,
            reserve: 2,
            state: "reserved"
        }
    ));
    assert!(matches!(
        launch_home_reservation::<()>(bounded, HomeActivation::Readable(true), true),
        LaunchHomeReservation::ReusedReceipt { state: "reused" }
    ));
    assert!(matches!(
        launch_home_reservation::<()>(
            FreshHomeCapacity::Unreadable,
            HomeActivation::Readable(false),
            false
        ),
        LaunchHomeReservation::Skip
    ));
    assert!(matches!(
        launch_home_reservation::<()>(
            FreshHomeCapacity::Unreadable,
            HomeActivation::Readable(true),
            false
        ),
        LaunchHomeReservation::Refused
    ));
    assert!(matches!(
        launch_home_reservation(bounded, HomeActivation::Driver(17), false),
        LaunchHomeReservation::Driver(17)
    ));
}

#[test]
fn receipt_is_read_only_for_terminal_or_reused_launches() {
    assert!(!launch_home_read_receipt(false, false));
    assert!(launch_home_read_receipt(false, true));
    assert!(launch_home_read_receipt(true, false));
}

#[test]
fn release_uses_the_actual_owner_and_reserved_state() {
    assert!(matches!(
        launch_home_release("owner", Some("different"), Some("reserved"), true),
        LaunchHomeRelease::Refused
    ));
    assert!(matches!(
        launch_home_release("owner", Some("owner"), Some("reserved"), true),
        LaunchHomeRelease::Update {
            state: "reserved",
            next: "released",
            decrement_pending: true
        }
    ));
    assert!(matches!(
        launch_home_release("owner", Some("owner"), Some("reserved"), false),
        LaunchHomeRelease::Update {
            state: "reserved",
            next: "reused",
            decrement_pending: true
        }
    ));
    assert!(matches!(
        launch_home_release("owner", Some("owner"), Some("reused"), true),
        LaunchHomeRelease::Update {
            state: "reused",
            next: "released",
            decrement_pending: false
        }
    ));
    for state in ["reused", "consumed", "released"] {
        assert!(matches!(
            launch_home_release("owner", Some("owner"), Some(state), false),
            LaunchHomeRelease::Skip
        ));
    }
    assert!(matches!(
        launch_home_release("owner", Some("owner"), Some("other"), false),
        LaunchHomeRelease::Refused
    ));
}

#[test]
fn pending_home_field_keeps_missing_and_refusal_cases() {
    assert_eq!(pending_home_field(PendingHomeField::Missing), Ok(0));
    assert_eq!(
        pending_home_field(PendingHomeField::Integer(i64::MAX)),
        Ok(i64::MAX as u64)
    );
    assert_eq!(
        pending_home_field(PendingHomeField::Integer(-1)),
        Err(PendingHomeError::Negative)
    );
    assert_eq!(
        pending_home_field(PendingHomeField::InvalidType),
        Err(PendingHomeError::InvalidType)
    );
}

#[test]
fn a_zero_pending_count_never_decrements() {
    assert!(!launch_home_can_decrement(0));
    assert!(launch_home_can_decrement(1));
}
