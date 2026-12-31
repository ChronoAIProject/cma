use super::home_retirement::attachment;
use cma_sandbox_ops::{
    home_retirement::native_retirement_cleanup,
    home_retirement_rules::{
        cleanup_claim_retained, cleanup_member_present_in, cleanup_members_retained,
    },
    outbox_home::{cleanup_extension, confirm_home_absence, HomeAbsenceError},
    outbox_home_rules::*,
};
use std::{
    cell::RefCell,
    sync::atomic::{AtomicBool, Ordering},
};

#[test]
fn native_home_coordinates_keep_their_original_grammars() {
    use cma_sandbox_ops::home_retirement_rules::{
        native_home_attachment_coordinates, native_home_claim_coordinates,
    };

    assert!(native_home_claim_coordinates(
        "claim",
        "claim-uid",
        " opaque V7 ",
        None
    ));
    assert!(native_home_claim_coordinates(
        "claim",
        "claim-uid",
        "7",
        Some("member")
    ));
    assert!(!native_home_claim_coordinates(
        "Claim",
        "claim-uid",
        "7",
        None
    ));
    assert!(!native_home_claim_coordinates(
        "claim",
        "claim-uid-",
        "7",
        None
    ));
    assert!(!native_home_claim_coordinates(
        "claim",
        "claim-uid",
        " \u{2003} ",
        None
    ));
    assert!(!native_home_claim_coordinates(
        "claim",
        "claim-uid",
        "a\u{7f}b",
        None
    ));
    assert!(!native_home_claim_coordinates(
        "claim",
        "claim-uid",
        "7",
        Some("-member")
    ));

    assert!(native_home_attachment_coordinates(
        &"a".repeat(63),
        "pvc-uid"
    ));
    assert!(!native_home_attachment_coordinates(
        &"a".repeat(64),
        "pvc-uid"
    ));
    assert!(!native_home_attachment_coordinates("member-uid", "pvc_uid"));
    assert!(!native_home_attachment_coordinates("", "pvc-uid"));
}

#[test]
fn historical_home_copies_and_explicit_reference_must_agree() {
    use cma_sandbox_ops::home_retirement_rules::{
        explicit_historical_home_reference_matches, historical_home_identity,
    };

    let home = String::from("home");
    assert_eq!(historical_home_identity(None, &home), Some("home"));
    let later = String::from("home");
    let retained = historical_home_identity(Some(&home), &later).unwrap();
    assert!(std::ptr::eq(retained, later.as_str()));
    assert_eq!(historical_home_identity(Some(&home), "foreign"), None);

    assert!(explicit_historical_home_reference_matches(
        "home",
        Some("home")
    ));
    assert!(!explicit_historical_home_reference_matches(
        "home",
        Some("foreign")
    ));
    assert!(!explicit_historical_home_reference_matches("home", None));
}

#[test]
fn historical_storage_keeps_the_primary_claim_and_exact_reference() {
    use cma_sandbox_ops::home_retirement_rules::{
        historical_storage_member, historical_storage_reference_matches,
    };

    let cleanup = Some(Some("cleanup"));
    assert_eq!(
        historical_storage_member(Some(Some("primary")), cleanup),
        Some("primary")
    );
    assert_eq!(historical_storage_member(Some(None), cleanup), None);
    assert_eq!(historical_storage_member(None, cleanup), Some("cleanup"));
    assert_eq!(historical_storage_member(None, Some(None)), None);

    assert!(historical_storage_reference_matches(
        Some(b"home-member"),
        Some(b"member")
    ));
    assert!(!historical_storage_reference_matches(
        Some(b"home-someone"),
        Some(b"member")
    ));
    assert!(!historical_storage_reference_matches(
        Some(b"disk-member"),
        Some(b"member")
    ));
    assert!(!historical_storage_reference_matches(
        Some(b"home-members"),
        Some(b"member")
    ));
    assert!(!historical_storage_reference_matches(
        Some(b"home"),
        Some(b"member")
    ));
    assert!(historical_storage_reference_matches(
        Some(b"unrelated"),
        None
    ));
    assert!(historical_storage_reference_matches(None, Some(b"member")));
}

#[test]
fn historical_native_home_keeps_recorded_identities() {
    use cma_sandbox_ops::home_retirement_rules::{
        historical_home_members_agree, recorded_claims_agree,
    };

    let partial = ("claim", "claim-uid", None);
    let exact = ("claim", "claim-uid", Some("member"));
    assert!(recorded_claims_agree(partial, exact));
    assert!(recorded_claims_agree(exact, partial));
    assert!(!recorded_claims_agree(
        exact,
        ("claim", "claim-uid", Some("other"))
    ));
    assert!(!recorded_claims_agree(partial, ("claim", "foreign", None)));
    assert!(!recorded_claims_agree(
        partial,
        ("other", "claim-uid", None)
    ));

    let receipt = (Some("member"), "member-uid", "pvc-uid");
    let unrelated = ("other", "foreign", Some("wrong-pvc"));
    assert!(historical_home_members_agree(receipt, &[]));
    assert!(historical_home_members_agree(
        receipt,
        &[unrelated, ("member", "member-uid", None)]
    ));
    assert!(!historical_home_members_agree(
        receipt,
        &[unrelated, ("member", "foreign", None)]
    ));
    assert!(!historical_home_members_agree(
        receipt,
        &[
            ("member", "member-uid", Some("pvc-uid")),
            ("member", "member-uid", Some("foreign"))
        ]
    ));
    assert!(historical_home_members_agree(
        (None, "member-uid", "pvc-uid"),
        &[("member", "foreign", Some("wrong-pvc"))]
    ));
}

#[test]
fn historical_generation_checks_the_original_runtime() {
    use cma_sandbox_ops::home_retirement_rules::historical_home_generation_target;

    let original = (Some("member"), "uid", 9);
    assert_eq!(
        historical_home_generation_target(original, ("member", Some("uid")), true),
        Some(9)
    );
    assert_eq!(
        historical_home_generation_target(original, ("member", None), true),
        Some(9)
    );
    assert_eq!(
        historical_home_generation_target(original, ("member", Some("other")), true),
        None
    );
    assert_eq!(
        historical_home_generation_target(original, ("member", Some("uid")), false),
        None
    );
    assert_eq!(
        historical_home_generation_target(original, ("foreign", Some("uid")), true),
        None
    );
    assert_eq!(
        historical_home_generation_target((None, "uid", 9), ("member", Some("uid")), true),
        None
    );
}

#[test]
fn migrated_home_runtime_rule() {
    let exact = ("original", "uid");
    assert!(migrated_home_runtime(exact, Some(exact), None, 3));
    assert!(migrated_home_runtime(exact, Some(exact), Some(Some(3)), 3));
    assert!(!migrated_home_runtime(exact, Some(exact), Some(None), 3));
    assert!(!migrated_home_runtime(
        exact,
        Some(("original", "replacement")),
        None,
        3
    ));
}

#[test]
fn migrated_home_reservation_rule() {
    assert!(migrated_home_reservation("op", Some("op"), Some(4), 4));
    assert!(!migrated_home_reservation("op", Some("other"), Some(4), 4));
    assert!(!migrated_home_reservation("op", Some("op"), None, 4));
}

#[test]
fn confirmed_home_allocation_rule() {
    assert!(confirmed_home_allocation(
        "home",
        "uid",
        Some("home"),
        "uid"
    ));
    assert!(!confirmed_home_allocation(
        "home",
        "uid",
        Some("home"),
        "replacement"
    ));
    assert!(!confirmed_home_allocation("home", "uid", None, "uid"));
}

#[test]
fn home_dispatch_fence_rule() {
    let origin = (4, "retire");
    assert!(home_dispatch_fence((2, "create"), origin, 1));
    assert!(home_dispatch_fence((4, "retire"), origin, 1));
    assert!(!home_dispatch_fence((4, "create"), origin, 1));
    assert!(!home_dispatch_fence((5, "retire"), origin, 1));
    assert!(!home_dispatch_fence((0, "retire"), origin, 1));
    assert!(!home_dispatch_fence((4, "retire"), origin, 0));
}

#[test]
fn home_evidence_id_utf8_byte_limit() {
    let largest = "é".repeat(128);
    assert!(home_evidence_id_fits(&largest));
    assert!(!home_evidence_id_fits(&format!("{largest}x")));
}

#[test]
fn home_group_requires_one_record_per_target() {
    assert!(home_finality_count_matches(2, 2));
    assert!(!home_finality_count_matches(0, 0));
    assert!(!home_finality_count_matches(2, 1));
    assert!(!home_finality_count_matches(2, 3));
}

#[test]
fn home_group_keeps_the_exact_specialized_receipt() {
    use HomeFinalityEvidence::{Confirmed, Dispatched, Invalid, Reservation};

    let dispatched = String::from("delete receipt");
    let reservation = String::from("native cleanup");
    let dispatch = Some(&dispatched);
    let cleanup = Some(&reservation);
    for (kind, options) in [
        (
            HomeTargetKind::Confirmed,
            [Confirmed, Invalid, Invalid, Invalid],
        ),
        (
            HomeTargetKind::Dispatched,
            [Invalid, Dispatched(&dispatched), Invalid, Invalid],
        ),
        (
            HomeTargetKind::Reservation,
            [Invalid, Invalid, Reservation(&reservation), Invalid],
        ),
    ] {
        for ((delete, observed), expected) in [
            (None, None),
            (dispatch, None),
            (None, cleanup),
            (dispatch, cleanup),
        ]
        .into_iter()
        .zip(options)
        {
            let evidence = home_finality_evidence(kind, delete, observed);
            assert_eq!(evidence, expected);
            match evidence {
                Dispatched(receipt) => assert!(std::ptr::eq(receipt, &dispatched)),
                Reservation(receipt) => assert!(std::ptr::eq(receipt, &reservation)),
                _ => {}
            }
        }
    }
}

#[test]
fn home_dispatch_authority_rule() {
    assert!(home_dispatch_authority(true, true, true));
    assert!(!home_dispatch_authority(true, true, false));
    assert!(!home_dispatch_authority(true, false, true));
}

#[test]
fn home_delete_ack_rule() {
    assert!(home_delete_ack(true, true, "debt-a", "debt-a"));
    assert!(!home_delete_ack(true, true, "debt-b", "debt-a"));
    assert!(!home_delete_ack(true, false, "debt-a", "debt-a"));
    assert!(!home_delete_ack(false, true, "debt-a", "debt-a"));
}

#[test]
fn home_delete_finality_rule() {
    assert!(home_delete_finality(true, true));
    assert!(!home_delete_finality(true, false));
    assert!(!home_delete_finality(false, true));
}

#[test]
fn cleanup_extension_keeps_the_original_claim_and_each_member() {
    let original = native_retirement_cleanup(&attachment()).unwrap();
    let mut extension = original.clone();
    extension.claim.as_mut().unwrap().resource_version = "8".into();
    assert!(cleanup_extension(&original, &extension));

    let mut missing = extension.clone();
    missing.members.clear();
    assert!(!cleanup_extension(&original, &missing));

    let mut replacement = extension.clone();
    replacement.members[0].pvc_uid = Some("replacement".into());
    assert!(!cleanup_extension(&original, &replacement));

    extension.claim.as_mut().unwrap().uid = "foreign".into();
    assert!(!cleanup_extension(&original, &extension));
}

#[test]
fn cleanup_retains_original_claim_and_all_members() {
    let claim = ("claim", "claim-uid", Some("member"));
    assert!(cleanup_claim_retained(None, Some(claim)));
    assert!(cleanup_claim_retained(
        Some(("claim", "claim-uid", None)),
        Some(claim)
    ));
    assert!(!cleanup_claim_retained(Some(claim), None));
    assert!(!cleanup_claim_retained(
        Some(claim),
        Some(("claim", "claim-uid", None))
    ));

    let first = ("first", "one", None);
    let second = ("second", "two", Some("pvc"));
    let foreign = ("other", "two", Some("pvc"));
    let wrong_pvc = ("second", "two", Some("foreign"));
    assert!(cleanup_member_present_in(
        second,
        &[foreign, wrong_pvc, second]
    ));
    assert!(!cleanup_member_present_in(second, &[foreign, wrong_pvc]));
    assert!(cleanup_members_retained(&[], &[]));
    assert!(cleanup_members_retained(
        &[first, second],
        &[second, foreign, ("first", "one", Some("new"))]
    ));
    assert!(!cleanup_members_retained(
        &[first, second],
        &[first, foreign]
    ));
    assert!(!cleanup_members_retained(
        &[first, second],
        &[first, ("second", "two", None)]
    ));
}

#[test]
fn cleanup_extension_preserves_the_request_and_original_members() {
    let mut original = native_retirement_cleanup(&attachment()).unwrap();
    original
        .members
        .push(layer3_adapter::agent_sandbox::NativePoolMember {
            name: "second".into(),
            uid: "second-uid".into(),
            pvc_uid: None,
        });
    let mut observed = original.clone();
    observed.members[1].pvc_uid = Some("new-pvc".into());
    observed.members.reverse();
    assert!(cleanup_extension(&original, &observed));
    observed.members[0].name = "foreign".into();
    assert!(!cleanup_extension(&original, &observed));
    observed.members[0].name = "second".into();
    observed.request.runtime_generation += 1;
    assert!(!cleanup_extension(&original, &observed));
}

#[tokio::test]
async fn native_cleanup_precedes_optional_volume_absence() {
    let live = AtomicBool::new(true);
    let current = || live.load(Ordering::Relaxed);
    let events = RefCell::new(Vec::new());

    let result = confirm_home_absence(
        &current,
        async {
            events.borrow_mut().push("provider cleanup");
            Ok::<_, &str>(())
        },
        Some(async {
            events.borrow_mut().push("volume absence");
            Ok(())
        }),
    )
    .await;
    assert_eq!(result, Ok(()));
    assert_eq!(*events.borrow(), ["provider cleanup", "volume absence"]);

    events.borrow_mut().clear();
    let result = confirm_home_absence(
        &current,
        async {
            events.borrow_mut().push("provider cleanup");
            Err("provider refusal")
        },
        Some(async {
            events.borrow_mut().push("volume absence");
            Ok(())
        }),
    )
    .await;
    assert_eq!(result, Err(HomeAbsenceError::Provider("provider refusal")));
    assert_eq!(*events.borrow(), ["provider cleanup"]);

    events.borrow_mut().clear();
    let result = confirm_home_absence(
        &current,
        async {
            events.borrow_mut().push("provider cleanup");
            live.store(false, Ordering::Relaxed);
            Ok::<_, &str>(())
        },
        Some(async {
            events.borrow_mut().push("volume absence");
            Ok(())
        }),
    )
    .await;
    assert_eq!(result, Err(HomeAbsenceError::CustodyLost));
    assert_eq!(*events.borrow(), ["provider cleanup"]);
}

#[test]
fn dispatched_home_preserves_the_original_target_and_acknowledgment() {
    let original = String::from("original");
    let confirmed = DispatchedHomeTarget::<&String, &String>::Confirmed(&original);
    assert_eq!(
        dispatched_home_route(confirmed, false),
        DispatchedHomeRoute::Refuse,
    );
    let confirmed = DispatchedHomeTarget::<&String, &String>::Confirmed(&original);
    let DispatchedHomeRoute::ReadFailedCreate(home) = dispatched_home_route(confirmed, true) else {
        panic!("the original Home debt uses its failed Create lookup");
    };
    assert!(std::ptr::eq(home, &original));
    let dispatched = DispatchedHomeTarget::<&String, &String>::Dispatched(&original);
    let DispatchedHomeRoute::Known(home) = dispatched_home_route(dispatched, false) else {
        panic!("the acknowledged dispatch is used directly");
    };
    assert!(std::ptr::eq(home, &original));
    assert_eq!(
        dispatched_home_route(DispatchedHomeTarget::<&String, &String>::Reservation, true),
        DispatchedHomeRoute::Refuse,
    );
    assert_eq!(
        home_delete_dispatch(None::<&String>),
        HomeDeleteDispatch::RequestAndCheckpoint,
    );
    let HomeDeleteDispatch::Reuse(ack) = home_delete_dispatch(Some(&original)) else {
        panic!("the original stored acknowledgement is reused");
    };
    assert!(std::ptr::eq(ack, &original));
}
