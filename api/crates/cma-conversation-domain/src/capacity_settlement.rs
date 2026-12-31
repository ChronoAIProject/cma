//! How a turn ends when the durable log of its Agent is full.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("capacity_settlement_spec.rs");

/// What the final rows of a full log keep.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapacitySettlement {
    /// The original end of the turn.
    Native,
    /// A failure with the visible part of the output.
    Failure,
    /// A failure alone. The output stays in private storage.
    Private,
}

/// The Agent whose log refused more rows.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FullLogTurn {
    pub running: bool,
    pub failed: bool,
    pub stopping: bool,
    pub cleaning: bool,
    pub settled: bool,
    /// The held output is empty or it belongs to this Agent state.
    pub output_current: bool,
}

// Rule — Only a running Agent without a failure, stop, cleanup or open work may end its turn because of a full log, and only after a real refusal of rows.
#[cfg_attr(verus_keep_ghost, verus_spec(settles =>
    ensures full_log_turn_rule(turn, refused, settles),
))]
pub fn settles_full_log(turn: FullLogTurn, refused: usize) -> bool {
    refused > 0
        && turn.running
        && !turn.failed
        && !turn.stopping
        && !turn.cleaning
        && turn.settled
        && turn.output_current
}

// Rule — The original end is kept only when the refused batch was allowed in size, closed the turn, left the Agent ready and holds exactly one terminal row. Otherwise the turn fails.
#[cfg_attr(verus_keep_ghost, verus_spec(settlement =>
    ensures capacity_settlement_rule(requested, rows, limit, closed, terminals, settlement),
))]
pub fn capacity_settlement(
    requested: CapacitySettlement,
    rows: usize,
    limit: usize,
    closed: bool,
    terminals: usize,
) -> CapacitySettlement {
    match requested {
        CapacitySettlement::Native if rows > limit || !closed || terminals != 1 => {
            CapacitySettlement::Failure
        }
        requested => requested,
    }
}

// Rule — When the final rows do not fit either, the original end gives way to a failure, and a failure with held output gives way to a private one. After that nothing smaller remains.
#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures smaller_settlement_rule(refused, output, next),
))]
pub fn smaller_settlement(refused: CapacitySettlement, output: bool) -> Option<CapacitySettlement> {
    match refused {
        CapacitySettlement::Native => Some(CapacitySettlement::Failure),
        CapacitySettlement::Failure if output => Some(CapacitySettlement::Private),
        _ => None,
    }
}
