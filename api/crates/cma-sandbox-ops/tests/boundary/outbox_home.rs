use super::home_retirement::attachment;
use cma_sandbox_ops::{
    home_retirement::native_retirement_cleanup,
    outbox_home::{cleanup_extension, confirm_home_absence, HomeAbsenceError},
    outbox_home_rules::*,
};
use std::{
    cell::RefCell,
    sync::atomic::{AtomicBool, Ordering},
};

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
    assert!(home_dispatch_fence(2, 4, false, 1));
    assert!(home_dispatch_fence(4, 4, true, 1));
    assert!(!home_dispatch_fence(4, 4, false, 1));
    assert!(!home_dispatch_fence(5, 4, true, 1));
    assert!(!home_dispatch_fence(0, 4, true, 1));
    assert!(!home_dispatch_fence(4, 4, true, 0));
}

#[test]
fn home_dispatch_authority_rule() {
    assert!(home_dispatch_authority(true, true, true));
    assert!(!home_dispatch_authority(true, true, false));
    assert!(!home_dispatch_authority(true, false, true));
}

#[test]
fn home_delete_ack_rule() {
    assert!(home_delete_ack(true, true, true));
    assert!(!home_delete_ack(true, true, false));
    assert!(!home_delete_ack(true, false, true));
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
