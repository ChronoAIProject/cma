//! Agreement of the original rows of one turn with its certified facts.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("turn_points_spec.rs");

/// The usage that one row reports. A final report belongs to the turn it is read for.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsagePoint {
    Final {
        input: u64,
        output: u64,
    },
    Update {
        turn: Option<u64>,
        input: u64,
        output: u64,
    },
    Other,
}

/// How one row ends a turn. `certified` compares its details with the certified outcome.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnEndPoint {
    Completed { turn: u64 },
    Failed { turn: u64, certified: bool },
    Interrupted { turn: u64, certified: bool },
    Other,
}

// Rule — A certified row names this turn and repeats the certified facts.
#[cfg_attr(verus_keep_ghost, verus_spec(matched =>
    ensures turn_point_rule(turn, named, same_facts, matched),
))]
pub fn matches_turn_point(turn: u64, named: Option<u64>, same_facts: bool) -> bool {
    match named {
        Some(named) => named == turn && same_facts,
        None => false,
    }
}

// Rule — The usage row reports exactly the certified tokens of this turn. An update for another turn reports nothing here.
#[cfg_attr(verus_keep_ghost, verus_spec(matched =>
    ensures usage_point_rule(turn, row, certified, matched),
))]
pub fn matches_usage_point(turn: u64, row: UsagePoint, certified: Option<(u64, u64)>) -> bool {
    let observed = match row {
        UsagePoint::Final { input, output } => Some((input, output)),
        UsagePoint::Update {
            turn: Some(named),
            input,
            output,
        } if named == turn => Some((input, output)),
        _ => None,
    };
    match (observed, certified) {
        (Some(observed), Some(certified)) => observed.0 == certified.0 && observed.1 == certified.1,
        (None, None) => true,
        _ => false,
    }
}

// Rule — The terminal row ends this turn at the certified time. A completion needs a completed source. A failure or an interruption needs the certified outcome and a source that did not complete.
#[cfg_attr(verus_keep_ghost, verus_spec(matched =>
    ensures turn_end_point_rule(turn, row, source_completed, same_time, matched),
))]
pub fn matches_turn_end(
    turn: u64,
    row: TurnEndPoint,
    source_completed: bool,
    same_time: bool,
) -> bool {
    same_time
        && match row {
            TurnEndPoint::Completed { turn: named } => named == turn && source_completed,
            TurnEndPoint::Failed {
                turn: named,
                certified,
            }
            | TurnEndPoint::Interrupted {
                turn: named,
                certified,
            } => named == turn && certified && !source_completed,
            TurnEndPoint::Other => false,
        }
}

// Rule — A failure before the write belongs to the operation directly before this turn and has the certified end time.
#[cfg_attr(verus_keep_ghost, verus_spec(matched =>
    ensures prewrite_point_rule(turn, operation, same_time, matched),
))]
pub fn matches_prewrite_point(turn: u64, operation: Option<u64>, same_time: bool) -> bool {
    match operation {
        Some(operation) => same_time && operation < turn && turn - operation == 1,
        None => false,
    }
}
