use cma_types::admission::CapacityKind;
use cma_usage::fresh_admission_rules::{FreshHomeCapacity, FreshHomeRoom};
use cma_usage::home_room_rules::*;

#[test]
fn only_a_positive_reserve_reads_the_cohort() {
    assert!(!home_cohort_read(0));
    assert!(home_cohort_read(1));
}

#[test]
fn public_reserve_saturates_before_the_fence_read() {
    assert_eq!(home_room_fence(1, 2, true), HomeRoomFence::Full);
    assert_eq!(home_room_fence(2, 2, true), HomeRoomFence::Full);
    assert_eq!(home_room_fence(4, 2, true), HomeRoomFence::Read(2));
    assert_eq!(home_room_fence(4, 2, false), HomeRoomFence::Read(4));
}

#[test]
fn pending_homes_reduce_the_live_count_bound() {
    assert_eq!(home_room_read(2, Ok(0)), HomeRoomRead::Count(2));
    assert_eq!(home_room_read(2, Ok(1)), HomeRoomRead::Count(1));
    assert_eq!(home_room_read(2, Ok(2)), HomeRoomRead::Full);
    assert_eq!(home_room_read(2, Ok(u64::MAX)), HomeRoomRead::Full);
    assert_eq!(home_room_read(2, Err(())), HomeRoomRead::Unreadable);
    assert_eq!(home_room_read(0, Err(())), HomeRoomRead::Full);
}

#[test]
fn room_is_full_at_the_bound() {
    assert_eq!(home_room_count(1, 2), FreshHomeRoom::Available);
    assert_eq!(home_room_count(2, 2), FreshHomeRoom::Full);
}

#[test]
fn only_full_room_refuses_early() {
    assert_eq!(
        home_room_precheck(FreshHomeRoom::Full),
        Some(CapacityKind::RetainedHomes)
    );
    assert_eq!(home_room_precheck(FreshHomeRoom::Unreadable), None);
    assert_eq!(home_room_precheck(FreshHomeRoom::Available), None);
}

#[test]
fn precheck_requires_readable_settings() {
    assert!(!home_precheck_settings(None));
    assert!(!home_precheck_settings(Some(false)));
    assert!(home_precheck_settings(Some(true)));
}

#[test]
fn precheck_uses_only_the_retained_home_bound() {
    assert_eq!(
        home_precheck_bound(FreshHomeCapacity::Bounded {
            limit: 0,
            reserve: 2
        }),
        Some((0, 2))
    );
    assert_eq!(home_precheck_bound(FreshHomeCapacity::Unlimited), None);
    assert_eq!(home_precheck_bound(FreshHomeCapacity::Unreadable), None);
}

#[test]
fn precheck_preserves_the_driver_error() {
    assert_eq!(
        home_precheck_activation(HomeActivation::Driver("connection lost")),
        Err("connection lost")
    );
    assert_eq!(
        home_precheck_activation::<&str>(HomeActivation::Readable(true)),
        Ok(true)
    );
    assert_eq!(
        home_precheck_activation::<&str>(HomeActivation::Readable(false)),
        Ok(false)
    );
    assert_eq!(
        home_precheck_activation::<&str>(HomeActivation::Unreadable),
        Ok(false)
    );
}
