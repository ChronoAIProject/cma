//! Positions of the original log rows that settle one dispatched command.
use crate::turn_points::TurnEndPoint;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("command_evidence_spec.rs");

/// Why a proved prefix cannot stand in for the start of the log.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrefixRefusal {
    NotAnOrdinaryMessage,
    NoEarlierRow,
}

/// The certified outcome of a turn, without its time and detail.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CertifiedOutcome {
    Active,
    Completed,
    Failed,
    Interrupted,
}

/// The rows of one command, next to the indexed facts of its turn.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandRows {
    pub message: bool,
    pub start: u64,
    pub fence: u64,
    pub delivery: u64,
    pub terminal: Option<u64>,
    pub prewrite: Option<u64>,
    pub approval: Option<u64>,
}

/// The indexed facts of the turn that a command belongs to.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexedTurn {
    pub turn: u64,
    pub end: Option<u64>,
    pub prewrite: Option<u64>,
    pub approval: Option<u64>,
}

// Rule — Evidence accepts only the immediately following row of the same Agent, with a valid time, until it is sealed.
#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures evidence_row_rule(sealed, same_agent, dated, cursor, sequence, next),
))]
pub fn next_evidence_row(
    sealed: bool,
    same_agent: bool,
    dated: bool,
    cursor: u64,
    sequence: u64,
) -> bool {
    !sealed && same_agent && dated && sequence > cursor && sequence - cursor == 1
}

// Rule — Evidence may start directly before the dispatch only for an ordinary message whose turn starts directly after it.
#[cfg_attr(verus_keep_ghost, verus_spec(start =>
    ensures evidence_prefix_rule(ordinary, operation, turn, start),
))]
pub fn evidence_prefix(ordinary: bool, operation: u64, turn: u64) -> Result<u64, PrefixRefusal> {
    if !ordinary || turn <= operation || turn - operation != 1 {
        return Err(PrefixRefusal::NotAnOrdinaryMessage);
    }
    if operation == 0 {
        return Err(PrefixRefusal::NoEarlierRow);
    }
    Ok(operation - 1)
}

// Rule — The rows of a command are those that the turn index names. A message is dispatched directly before its turn. A control is dispatched inside the turn.
#[cfg_attr(verus_keep_ghost, verus_spec(matched =>
    ensures command_rows_rule(rows, operation, facts, matched),
))]
pub fn matches_command_rows(rows: CommandRows, operation: u64, facts: IndexedTurn) -> bool {
    let prewrite = if rows.message { facts.prewrite } else { None };
    if rows.start != facts.turn
        || rows.fence != operation
        || rows.delivery < rows.fence
        || rows.terminal != facts.end
        || rows.prewrite != prewrite
        || rows.approval != facts.approval
    {
        return false;
    }
    if rows.message {
        rows.start > rows.fence && rows.start - rows.fence == 1
    } else {
        rows.fence > rows.start
            && match facts.end {
                Some(end) => rows.fence < end,
                None => true,
            }
    }
}

// Rule — A stop or deletion closes the approvals of an unfinished message only when it came after the delivery, the turn start and the last approval change, and when no approval is pending.
#[cfg_attr(verus_keep_ghost, verus_spec(closes =>
    ensures approval_close_rule(ended, pending, rows, close, closes),
))]
pub fn closes_approvals(ended: bool, pending: bool, rows: CommandRows, close: u64) -> bool {
    ended
        && !pending
        && rows.message
        && rows.terminal.is_none()
        && close > rows.delivery
        && close > rows.start
        && match rows.approval {
            Some(approval) => close > approval,
            None => true,
        }
}

// Rule — A pending approval was requested inside the unfinished turn, no later than the last approval change.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures pending_approval_rule(facts, requested, sequence, valid),
))]
pub fn valid_pending_approval(facts: IndexedTurn, requested: bool, sequence: u64) -> bool {
    match (facts.end, facts.approval) {
        (None, Some(last)) => requested && facts.turn < sequence && sequence <= last,
        _ => false,
    }
}

// Rule — A failure before the write is the delivery row itself, directly before the end of the turn and at the same time.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures prewrite_end_rule(sequence, end, is_delivery, same_time, valid),
))]
pub fn valid_prewrite_end(
    sequence: u64,
    end: Option<u64>,
    is_delivery: bool,
    same_time: bool,
) -> bool {
    match end {
        Some(end) => is_delivery && same_time && sequence < end && end - sequence == 1,
        None => false,
    }
}

// Rule — Each certified row belongs to the same Agent, has a valid time and lies between the first row and the captured head.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures certified_row_rule(sequence, through, same_agent, dated, valid),
))]
pub fn valid_certified_row(sequence: u64, through: u64, same_agent: bool, dated: bool) -> bool {
    same_agent && dated && sequence != 0 && sequence <= through
}

// Rule — An active turn has no terminal row. A finished turn has its own row at the certified time. A completed source with lost output counts as failed, but keeps its completion row.
#[cfg_attr(verus_keep_ghost, verus_spec(matched =>
    ensures certified_end_rule(turn, row, outcome, source_completed, lost_frames, same_time, matched),
))]
pub fn matches_certified_end(
    turn: u64,
    row: Option<TurnEndPoint>,
    outcome: CertifiedOutcome,
    source_completed: bool,
    lost_frames: u64,
    same_time: bool,
) -> bool {
    match (row, outcome) {
        (None, CertifiedOutcome::Active) => true,
        (Some(TurnEndPoint::Completed { turn: named }), CertifiedOutcome::Completed) => {
            same_time && named == turn && source_completed
        }
        (Some(TurnEndPoint::Completed { turn: named }), CertifiedOutcome::Failed) => {
            same_time && named == turn && source_completed && lost_frames > 0
        }
        (Some(TurnEndPoint::Interrupted { turn: named, .. }), CertifiedOutcome::Interrupted) => {
            same_time && named == turn
        }
        (
            Some(TurnEndPoint::Failed {
                turn: named,
                certified,
            }),
            CertifiedOutcome::Failed,
        ) => same_time && named == turn && certified && !source_completed,
        _ => false,
    }
}

// Rule — Evidence settles a command only when it read the same Agent through its exact head, saw the dispatch and the turn, and no later observation exists.
#[cfg_attr(verus_keep_ghost, verus_spec(settles =>
    ensures settled_head_rule(same_command, seen, cursor, head, observed, settles),
))]
pub fn settles_captured_head(
    same_command: bool,
    seen: bool,
    cursor: u64,
    head: u64,
    observed: Option<u64>,
) -> bool {
    same_command
        && seen
        && cursor == head
        && match observed {
            Some(observed) => observed <= cursor,
            None => true,
        }
}
