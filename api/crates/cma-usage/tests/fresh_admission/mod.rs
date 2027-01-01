use cma_usage::{
    admission::{AdmissionCeilings, ExistingReserve},
    fresh_admission_rules::*,
};

#[test]
fn stopped_or_unreadable_control_refuses_before_home_policy() {
    for creates_home in [false, true] {
        assert_eq!(
            fresh_control_plan(None, creates_home),
            FreshControlPlan::Allow
        );
        assert_eq!(
            fresh_control_plan(Some(false), creates_home),
            FreshControlPlan::Paused
        );
    }
    assert_eq!(
        fresh_control_plan(Some(true), false),
        FreshControlPlan::Allow
    );
    assert_eq!(
        fresh_control_plan(Some(true), true),
        FreshControlPlan::ReadCeilings
    );
}

#[test]
fn home_capacity_keeps_the_effective_limit_and_reserve() {
    let settings = Ok(AdmissionCeilings {
        retained_homes: Some(4),
        existing_reserve: ExistingReserve {
            retained_homes: Some(2),
            ..Default::default()
        },
        ..Default::default()
    });
    assert_eq!(
        fresh_home_capacity(&settings, 3),
        FreshHomeCapacity::Bounded {
            limit: 3,
            reserve: 2
        }
    );
    assert_eq!(
        fresh_home_capacity(&settings, 0),
        FreshHomeCapacity::Bounded {
            limit: 4,
            reserve: 2
        }
    );
    assert_eq!(
        fresh_home_capacity(&Ok(AdmissionCeilings::default()), 0),
        FreshHomeCapacity::Unlimited
    );
    assert_eq!(
        fresh_home_capacity(&Err(()), 3),
        FreshHomeCapacity::Unreadable
    );
}

#[test]
fn unreadable_policy_refuses_after_active_result() {
    assert_eq!(
        fresh_home_after_activation(FreshHomeCapacity::Unreadable, false),
        FreshHomePlan::Allow
    );
    assert_eq!(
        fresh_home_after_activation(FreshHomeCapacity::Unreadable, true),
        FreshHomePlan::Refuse
    );
    assert_eq!(
        fresh_home_after_activation(
            FreshHomeCapacity::Bounded {
                limit: 4,
                reserve: 1
            },
            true
        ),
        FreshHomePlan::CheckRoom {
            limit: 4,
            reserve: 1
        }
    );
}

#[test]
fn only_available_room_passes() {
    assert!(fresh_room_available(FreshHomeRoom::Available));
    assert!(!fresh_room_available(FreshHomeRoom::Full));
    assert!(!fresh_room_available(FreshHomeRoom::Unreadable));
}

#[test]
fn activation_is_read_for_bounded_or_unreadable_policy() {
    assert!(fresh_home_needs_activation(FreshHomeCapacity::Unreadable));
    assert!(fresh_home_needs_activation(FreshHomeCapacity::Bounded {
        limit: 0,
        reserve: 0
    }));
    assert!(!fresh_home_needs_activation(FreshHomeCapacity::Unlimited));
}
