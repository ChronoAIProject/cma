use cma_operation_runner::shard_lifecycle::{
    lifecycle_generations_match, lifecycle_lane_wake, lifecycle_scope_windows,
};
use vstd::prelude::*;

verus! {

pub fn check_lifecycle_generations_match(member: u64, view: u64) {
    let matched = lifecycle_generations_match(member, view);
    assert(matched ==> member == view);
    let equal = lifecycle_generations_match(9, 9);
    assert(equal); // checks lifecycle_generations_match_result with check_lifecycle_generations_match in shard_lifecycle::generation_needs_the_same_placement
    let changed = lifecycle_generations_match(9, 10);
    assert(!changed);
}

pub fn check_lifecycle_scope_windows(member: i128, view: i128) {
    let live = lifecycle_scope_windows(member, view);
    assert(live ==> member > 0 && view > 0);
    let remaining = lifecycle_scope_windows(1, 1);
    assert(remaining); // checks lifecycle_scope_windows_result with check_lifecycle_scope_windows in shard_lifecycle::both_scope_deadlines_must_be_live
    let expired_member = lifecycle_scope_windows(0, 1);
    let expired_view = lifecycle_scope_windows(1, 0);
    assert(!expired_member && !expired_view);
}

pub fn check_lifecycle_lane_wake() {
    let revised = lifecycle_lane_wake(true, true);
    assert(revised); // checks lifecycle_lane_wake_result with check_lifecycle_lane_wake in shard_lifecycle::only_a_revised_placement_requests_a_lane_readiness_sample
    let unchanged = lifecycle_lane_wake(false, true);
    let quiet = lifecycle_lane_wake(true, false);
    assert(!unchanged && !quiet);
}

}
