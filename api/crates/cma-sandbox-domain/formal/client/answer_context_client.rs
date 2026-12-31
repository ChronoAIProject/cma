use cma_sandbox_domain::answer_context::answer_context_coordinates_valid;
use vstd::prelude::*;

verus! {

pub fn check_answer_context_coordinates(turn: u64, answer: u64) {
    let allowed = answer_context_coordinates_valid(turn, answer);
    assert(allowed ==> 0 < turn < answer && answer <= i64::MAX as u64);
    let highest = i64::MAX as u64;
    let accepted = answer_context_coordinates_valid(highest - 1, highest);
    let too_high = answer_context_coordinates_valid(highest - 1, highest + 1);
    let equal = answer_context_coordinates_valid(1, 1);
    let zero = answer_context_coordinates_valid(0, 1);
    assert(accepted && !too_high && !equal && !zero); // checks answer_context_coordinates_rule with answer_context_client::check_answer_context_coordinates in title_log_projection::answer_context_requires_order_and_signed_storage_bounds
}

}
