use cma_usage::admission::{AdmissionCause, AdmissionCeilings};
use cma_usage::fresh_admission_rules::FreshHomeCapacity;
use cma_usage::global_admission_rules::*;
use cma_usage::home_room_rules::HomeActivation;

#[test]
fn activation_read_preserves_the_unlimited_trigger_exception() {
    assert!(global_activation_read(
        HomeAdmissionOrigin::Trigger,
        FreshHomeCapacity::Unlimited,
    ));
    assert!(!global_activation_read(
        HomeAdmissionOrigin::Manual,
        FreshHomeCapacity::Unlimited,
    ));
    assert!(global_activation_read(
        HomeAdmissionOrigin::Lifecycle,
        FreshHomeCapacity::Unreadable,
    ));
}

#[test]
fn activation_keeps_refusal_legacy_and_driver_distinct() {
    assert!(matches!(
        global_activation::<u64>(HomeActivation::Unreadable),
        GlobalActivation::Refuse
    ));
    assert!(matches!(
        global_activation::<u64>(HomeActivation::Readable(false)),
        GlobalActivation::Legacy
    ));
    assert!(matches!(
        global_activation::<u64>(HomeActivation::Readable(true)),
        GlobalActivation::Enforce
    ));
    assert!(matches!(
        global_activation(HomeActivation::Driver(17u64)),
        GlobalActivation::Driver(17)
    ));
}

#[test]
fn zero_legacy_limit_skips_the_count() {
    assert_eq!(global_legacy_limit(0), None);
    assert_eq!(global_legacy_limit(1), Some(1));
    assert_eq!(global_legacy_limit(u16::MAX), Some(u64::from(u16::MAX)));
}

#[test]
fn fresh_and_lifecycle_hold_while_continuations_can_fall_back() {
    use AdmissionCause::{Continuation, Fresh};
    use GlobalReservationKind::{Legacy, Reused};
    use HomeAdmissionOrigin::{Lifecycle, Manual, Trigger};

    let unavailable = Err(());
    assert!(matches!(
        global_admission_policy(Fresh, Manual, false, Legacy, &unavailable),
        GlobalAdmissionPolicy::Refuse
    ));
    assert!(matches!(
        global_admission_policy(Continuation, Lifecycle, false, Legacy, &unavailable),
        GlobalAdmissionPolicy::Refuse
    ));
    assert!(matches!(
        global_admission_policy(Continuation, Manual, true, Legacy, &unavailable),
        GlobalAdmissionPolicy::Deployment
    ));
    assert!(matches!(
        global_admission_policy(Continuation, Trigger, false, Reused, &unavailable),
        GlobalAdmissionPolicy::Deployment
    ));
    let settings = Ok(AdmissionCeilings {
        retained_homes: Some(4),
        ..Default::default()
    });
    assert!(matches!(
        global_admission_policy(Continuation, Manual, true, Legacy, &settings),
        GlobalAdmissionPolicy::Operator(value) if value.retained_homes == Some(4)
    ));
    assert!(matches!(
        global_admission_policy(Continuation, Trigger, false, Legacy, &settings),
        GlobalAdmissionPolicy::Deployment
    ));
}

#[test]
fn reservation_kind_selects_the_order_of_fence_and_count() {
    use GlobalReservationKind::{Legacy, Reserved, Reused};

    let bound = Some((4, 2));
    assert_eq!(
        global_admission_path(bound, Legacy),
        GlobalAdmissionPath::Count {
            limit: 4,
            reserve: 2,
            fence: GlobalFenceOrder::AfterCount
        },
    );
    assert_eq!(
        global_admission_path(bound, Reserved),
        GlobalAdmissionPath::Count {
            limit: 4,
            reserve: 2,
            fence: GlobalFenceOrder::CompleteBeforeCount
        },
    );
    assert_eq!(
        global_admission_path(bound, Reused),
        GlobalAdmissionPath::Count {
            limit: 4,
            reserve: 2,
            fence: GlobalFenceOrder::CompleteAfterCount
        },
    );
    assert_eq!(
        global_admission_path(None, Reserved),
        GlobalAdmissionPath::CompleteWithoutCount
    );
    assert_eq!(
        global_admission_path(None, Reused),
        GlobalAdmissionPath::CompleteWithoutCount
    );
    assert_eq!(
        global_admission_path(None, Legacy),
        GlobalAdmissionPath::Skip
    );
}

#[test]
fn bound_and_zero_reserve_skip_cohort_reads() {
    assert!(!global_public_cohort_read(4, true));
    assert!(global_public_cohort_read(4, false));
    assert!(!global_public_cohort_read(0, false));
}

#[test]
fn pending_count_respects_admission_authority() {
    use AdmissionCause::{Continuation, Fresh};
    use GlobalReservationKind::{Legacy, Reserved, Reused};
    use HomeAdmissionOrigin::{Lifecycle, Manual, Trigger};

    assert!(!global_pending_read(Continuation, Trigger, false, Legacy));
    assert!(!global_pending_read(Continuation, Trigger, true, Legacy));
    assert!(!global_pending_read(Continuation, Manual, false, Legacy));
    assert!(global_pending_read(Continuation, Trigger, false, Reserved));
    assert!(global_pending_read(Continuation, Trigger, false, Reused));
    assert!(global_pending_read(Continuation, Manual, true, Legacy));
    assert!(global_pending_read(Continuation, Lifecycle, false, Legacy));
    assert!(global_pending_read(Fresh, Manual, false, Legacy));
}
