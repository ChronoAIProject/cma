use cma_conversation_domain::output_coalesce_policy::admits_output_coalesce_policy;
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

}
