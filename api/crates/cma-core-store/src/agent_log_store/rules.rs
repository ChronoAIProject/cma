//! Which rows of one captured Agent log a visitor, a point read and a command read may return.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// A visit ends inside the captured log and starts one row earlier for a caller that needs the predecessor.
/// An absent Agent has an empty log.
#[cfg_attr(verus_keep_ghost, verus_spec(span => ensures log_visit_span_rule(after, through, limit, predecessor, head, span)))]
pub fn visit_span(
    after: u64,
    through: u64,
    limit: u16,
    predecessor: bool,
    head: Option<u64>,
) -> Option<(u64, u64)> {
    let head = match head {
        Some(head) => head,
        None => 0,
    };
    if through < after || through > head {
        return None;
    }
    let room = through - after;
    let rows = limit as u64;
    let end = after + if rows < room { rows } else { room };
    let start = if predecessor && after > 0 {
        after - 1
    } else {
        after
    };
    Some((start, end))
}

/// Positions start at one and end at the captured head.
#[cfg_attr(verus_keep_ghost, verus_spec(inside => ensures requested_position_rule(sequence, head, inside)))]
pub fn position_in_log(sequence: u64, head: u64) -> bool {
    sequence != 0 && sequence <= head
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandRow {
    Operation,
    Turn,
    Other,
}

/// A found row fills the operation of its command first, then the turn, and each of them once.
#[cfg_attr(verus_keep_ghost, verus_spec(row => ensures log_command_row_rule(agent, owner, sequence, operation, turn, row)))]
pub fn command_row<T>(
    agent: &str,
    owner: &str,
    sequence: u64,
    operation: (u64, Option<&T>),
    turn: (u64, Option<&T>),
) -> CommandRow {
    if owner != agent {
        CommandRow::Other
    } else if sequence == operation.0 && operation.1.is_none() {
        CommandRow::Operation
    } else if sequence == turn.0 && turn.1.is_none() {
        CommandRow::Turn
    } else {
        CommandRow::Other
    }
}
