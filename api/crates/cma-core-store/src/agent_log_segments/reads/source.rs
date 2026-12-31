use crate::agent_log_reader_rules::{retained_turn_start, source_row, SourceRow};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("source_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SourceEvent {
    Created,
    TurnStarted(u64),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DecodedSource<'a> {
    pub agent: &'a str,
    pub sequence: u64,
    pub event: SourceEvent,
}

/// Preserve the original source-position and creation refusal precedence.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures decoded_source_row_rule(agent, row, expected, end, result),
))]
pub fn check_source_row(agent: &str, row: DecodedSource<'_>, expected: i64, end: i64) -> SourceRow {
    let signed = if row.sequence <= i64::MAX as u64 {
        Some(row.sequence as i64)
    } else {
        None
    };
    source_row(
        row.agent == agent,
        signed,
        expected,
        end,
        matches!(row.event, SourceEvent::Created),
    )
}

/// A retained witness proves only the original Agent's start of this turn.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retained_turn_witness_rule(agent, turn, row, result),
))]
pub fn turn_witness(agent: &str, turn: u64, row: Option<DecodedSource<'_>>) -> bool {
    let Some(row) = row else {
        return false;
    };
    let start = match row.event {
        SourceEvent::TurnStarted(sequence) => Some(sequence),
        _ => None,
    };
    retained_turn_start(turn, row.agent == agent, row.sequence, start)
}
