use cma_types::admission::CapacityKind;
use cma_usage::fresh_admission_rules::{FreshHomeCapacity, FreshHomeRoom};
use cma_usage::home_room_rules::*;
use vstd::prelude::*;

verus! {

fn check_home_cohort_read() {
    let zero = home_cohort_read(0);
    let positive = home_cohort_read(1);
    assert(!zero); // checks home_cohort_read_rule as home_cohort_read with check_home_cohort_read in home_room::only_a_positive_reserve_reads_the_cohort
    assert(positive);
}

fn check_home_room_fence() {
    let exhausted = home_room_fence(1, 2, true);
    let reserved = home_room_fence(4, 2, true);
    let ordinary = home_room_fence(4, 2, false);
    assert(exhausted is Full); // checks home_room_fence_rule as home_room_fence with check_home_room_fence in home_room::public_reserve_saturates_before_the_fence_read
    assert(reserved == HomeRoomFence::Read(2) && ordinary == HomeRoomFence::Read(4));
}

fn check_home_room_read() {
    let exhausted = home_room_read(2, Ok(3));
    let unreadable = home_room_read(2, Err(()));
    let count = home_room_read(2, Ok(1));
    let zero = home_room_read(0, Err(()));
    assert(exhausted is Full); // checks home_room_read_rule as home_room_read with check_home_room_read in home_room::pending_homes_reduce_the_live_count_bound
    assert(unreadable is Unreadable && count == HomeRoomRead::Count(1) && zero is Full);
}

fn check_home_room_count() {
    let at_limit = home_room_count(2, 2);
    let below = home_room_count(1, 2);
    assert(at_limit is Full); // checks home_room_count_rule as home_room_count with check_home_room_count in home_room::room_is_full_at_the_bound
    assert(below is Available);
}

fn check_home_room_precheck() {
    let full = home_room_precheck(FreshHomeRoom::Full);
    let unreadable = home_room_precheck(FreshHomeRoom::Unreadable);
    let available = home_room_precheck(FreshHomeRoom::Available);
    assert(unreadable.is_none()); // checks home_room_precheck_rule as home_room_precheck with check_home_room_precheck in home_room::only_full_room_refuses_early
    assert(full == Some(CapacityKind::RetainedHomes) && available.is_none());
}

fn check_home_precheck_settings() {
    let missing = home_precheck_settings(None);
    let invalid = home_precheck_settings(Some(false));
    let valid = home_precheck_settings(Some(true));
    assert(!invalid); // checks home_precheck_settings_rule as home_precheck_settings with check_home_precheck_settings in home_room::precheck_requires_readable_settings
    assert(!missing && valid);
}

fn check_home_precheck_bound() {
    let bounded = home_precheck_bound(FreshHomeCapacity::Bounded { limit: 0, reserve: 2 });
    let unlimited = home_precheck_bound(FreshHomeCapacity::Unlimited);
    let unreadable = home_precheck_bound(FreshHomeCapacity::Unreadable);
    assert(bounded == Some((0, 2))); // checks home_precheck_bound_rule as home_precheck_bound with check_home_precheck_bound in home_room::precheck_uses_only_the_retained_home_bound
    assert(unlimited.is_none() && unreadable.is_none());
}

fn check_home_precheck_activation() {
    let active = home_precheck_activation::<u64>(HomeActivation::Readable(true));
    let inactive = home_precheck_activation::<u64>(HomeActivation::Readable(false));
    let unreadable = home_precheck_activation::<u64>(HomeActivation::Unreadable);
    let failed = home_precheck_activation(HomeActivation::Driver(43u64));
    assert(failed == Err(43)); // checks home_precheck_activation_rule as home_precheck_activation with check_home_precheck_activation in home_room::precheck_preserves_the_driver_error
    assert(active == Ok(true) && inactive == Ok(false) && unreadable == Ok(false));
}

}
