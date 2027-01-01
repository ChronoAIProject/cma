#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("answer_context_spec.rs");

/// Validate the retained turn and answer coordinates before publication or binding.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures answer_context_coordinates_rule(turn, answer, valid)))]
pub fn answer_context_coordinates_valid(turn: u64, answer: u64) -> bool {
    turn != 0 && answer > turn && answer <= i64::MAX as u64
}
