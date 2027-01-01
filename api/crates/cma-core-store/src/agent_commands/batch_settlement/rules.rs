//! Which retirements are valid, and which budgets a batch of them settles.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::agent_commands::unfinished_settlement::rules::cutoff_is_valid;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — A retirement needs its operation, a readable time and a cutoff that is not before the stored history. The cutoff of a running turn is later than that history.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures valid_retirement_rule(has_operation, readable_time, cutoff, last_seq, in_turn, valid)))]
pub fn retirement_is_valid(
    has_operation: bool,
    readable_time: bool,
    cutoff: u64,
    last_seq: u64,
    in_turn: bool,
) -> bool {
    has_operation && cutoff_is_valid(readable_time, cutoff, last_seq, in_turn)
}

// Rule — A budget may exist unless the rows that were read before show that there is none.
#[cfg_attr(verus_keep_ghost, verus_spec(may => ensures possible_budget_rule(read, may)))]
pub fn budget_may_exist(read: Option<bool>) -> bool {
    match read {
        Some(found) => found,
        None => true,
    }
}

// Rule — The reservation of an interrupted command is released when the command was never sent and its budget may exist.
#[cfg_attr(verus_keep_ghost, verus_spec(released => ensures released_reservation_rule(sent, read, released)))]
pub fn reservation_is_released(sent: bool, read: Option<bool>) -> bool {
    !sent && budget_may_exist(read)
}
