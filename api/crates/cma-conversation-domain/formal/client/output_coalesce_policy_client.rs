use cma_conversation_domain::output_coalesce_policy::{
    admits_output_coalesce_policy, quiet_output_has_room,
};
use vstd::prelude::*;

verus! {

pub fn check_output_coalesce_policy(age_ns: u128, frames: usize) {
    let actual = admits_output_coalesce_policy(age_ns, frames);
    let first = admits_output_coalesce_policy(1_000_000, 1);
    let last = admits_output_coalesce_policy(1_000_000_000, 128);
    let early = admits_output_coalesce_policy(999_999, 16);
    let late = admits_output_coalesce_policy(1_000_000_001, 16);
    let empty = admits_output_coalesce_policy(500_000_000, 0);
    let too_many = admits_output_coalesce_policy(500_000_000, 129);
    let ghost bounded = 1_000_000 <= age_ns <= 1_000_000_000 && 1 <= frames <= 128;
    assert(actual == bounded && first && last && !early && !late && !empty && !too_many); // checks output_coalesce_policy_rule with check_output_coalesce_policy in output_coalesce_policy::age_and_frame_bounds_are_inclusive
}

pub fn check_quiet_output_has_room(buffered: usize, limit: usize) {
    let allowed = quiet_output_has_room(buffered, limit);
    let last_quiet = quiet_output_has_room(126, 128);
    let trigger_write = quiet_output_has_room(127, 128);
    let one_slot = quiet_output_has_room(0, 1);
    let empty_limit = quiet_output_has_room(0, 0);
    let wide_limit = quiet_output_has_room(usize::MAX - 2, usize::MAX);
    let full = quiet_output_has_room(usize::MAX, usize::MAX);
    let ghost reserves_write = buffered as int + 1 < limit as int;
    assert(allowed == reserves_write && last_quiet && !trigger_write && !one_slot && !empty_limit && wide_limit && !full); // checks quiet_output_has_room_rule with check_quiet_output_has_room in output_coalesce_policy::a_quiet_frame_leaves_one_slot_for_the_write
}

}
