//! Whether two log rows prove which command produced the output of a turn.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("output_binding_spec.rs");

// Rule — The dispatch row has the bound position and time, belongs to the same Agent and fences the bound operation.
#[cfg_attr(verus_keep_ghost, verus_spec(proves =>
    ensures output_fence_rule(same_agent, sequence, operation, same_time, fences, proves),
))]
pub fn row_proves_dispatch(
    same_agent: bool,
    sequence: u64,
    operation: u64,
    same_time: bool,
    fences: bool,
) -> bool {
    same_agent && sequence == operation && same_time && fences
}

// Rule — The turn row starts the bound turn at its own position, for the same Agent and from the bound command.
#[cfg_attr(verus_keep_ghost, verus_spec(proves =>
    ensures output_turn_rule(same_agent, sequence, started, turn, same_origin, proves),
))]
pub fn row_proves_turn(
    same_agent: bool,
    sequence: u64,
    started: Option<u64>,
    turn: u64,
    same_origin: bool,
) -> bool {
    match started {
        Some(started) => same_agent && sequence == turn && started == turn && same_origin,
        None => false,
    }
}
