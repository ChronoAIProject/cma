use cma_usage::admission::{AdmissionCeilings, ExistingReserve};
use cma_usage::fresh_admission_rules::*;
use vstd::prelude::*;

verus! {

fn check_fresh_control_plan() {
    let missing = fresh_control_plan(None, true);
    let stopped = fresh_control_plan(Some(false), true);
    let home = fresh_control_plan(Some(true), true);
    let no_home = fresh_control_plan(Some(true), false);
    assert(stopped is Paused); // checks fresh_control_plan_rule as fresh_control_plan with check_fresh_control_plan in fresh_admission::stopped_or_unreadable_control_refuses_before_home_policy
    assert(missing is Allow && home is ReadCeilings && no_home is Allow);
}

fn check_fresh_home_capacity() {
    let settings = Ok(AdmissionCeilings {
        registrations: None, retained_homes: Some(4), active_sessions: None,
        owner_active_sessions: None,
        existing_reserve: ExistingReserve { retained_homes: Some(2), active_sessions: None },
    });
    let limited = fresh_home_capacity(&settings, 3);
    let unreadable = fresh_home_capacity(&Err(()), 3);
    assert(limited matches FreshHomeCapacity::Bounded {limit, reserve} && limit == 3 && reserve == 2); // checks fresh_home_capacity_rule as fresh_home_capacity with check_fresh_home_capacity in fresh_admission::home_capacity_keeps_the_effective_limit_and_reserve
    assert(unreadable is Unreadable);
}

fn check_fresh_home_after_activation() {
    let inactive = fresh_home_after_activation(FreshHomeCapacity::Unreadable, false);
    let active = fresh_home_after_activation(FreshHomeCapacity::Unreadable, true);
    let bounded = fresh_home_after_activation(FreshHomeCapacity::Bounded {limit: 4, reserve: 1}, true);
    assert(active is Refuse); // checks fresh_home_activation_rule as fresh_home_after_activation with check_fresh_home_after_activation in fresh_admission::unreadable_policy_refuses_after_active_result
    assert(inactive is Allow);
    assert(bounded matches FreshHomePlan::CheckRoom {limit, reserve} && limit == 4 && reserve == 1);
}

fn check_fresh_room_available() {
    let unreadable = fresh_room_available(FreshHomeRoom::Unreadable);
    let full = fresh_room_available(FreshHomeRoom::Full);
    let available = fresh_room_available(FreshHomeRoom::Available);
    assert(!unreadable); // checks fresh_room_available_rule as fresh_room_available with check_fresh_room_available in fresh_admission::only_available_room_passes
    assert(!full && available);
}

fn check_fresh_home_needs_activation() {
    let unreadable = fresh_home_needs_activation(FreshHomeCapacity::Unreadable);
    let unlimited = fresh_home_needs_activation(FreshHomeCapacity::Unlimited);
    let bounded = fresh_home_needs_activation(FreshHomeCapacity::Bounded {limit: 0, reserve: 0});
    assert(unreadable); // checks fresh_home_needs_activation_rule as fresh_home_needs_activation with check_fresh_home_needs_activation in fresh_admission::activation_is_read_for_bounded_or_unreadable_policy
    assert(!unlimited && bounded);
}

}
