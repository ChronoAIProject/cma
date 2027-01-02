//! Which evidence records are output rows, how each is stored and in which order.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::agent_log_codec::turn::LogEvent;

#[cfg(verus_keep_ghost)]
include!("output_record_rules_spec.rs");

/// Every evidence record by its own kind. The three output records carry their content.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecordCase<I, C, T> {
    TurnOutput(I),
    OutputChange(C),
    ToolOutput(T),
    Turn,
    Message,
    Queued,
    Approval,
    Operation,
}

/// The parts of the key under which an output row is stored.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OutputKey<'a> {
    Turn(u64),
    Change { turn: u64, ordinal: u64 },
    Tool { turn: u64, call: &'a str },
}

/// The envelope of one output row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OutputRecordRow<'a> {
    pub kind: &'static str,
    pub key: OutputKey<'a>,
    /// Turn and ordinal as the two indexed seek fields.
    pub position: Option<(i64, i64)>,
}

/// Rule — Only the three output records become output rows, each under its own kind and key. Only a change is indexed, and its position must fit the stored integers.
#[cfg_attr(verus_keep_ghost, verus_spec(row => ensures output_record_row_rule(record, row)))]
pub fn output_record_row<'a>(
    record: RecordCase<u64, (u64, u64), (u64, &'a str)>,
) -> Option<OutputRecordRow<'a>> {
    match record {
        RecordCase::TurnOutput(turn) => Some(OutputRecordRow {
            kind: "turn_output",
            key: OutputKey::Turn(turn),
            position: None,
        }),
        RecordCase::OutputChange((turn, ordinal)) => {
            if turn > i64::MAX as u64 || ordinal > i64::MAX as u64 {
                return None;
            }
            Some(OutputRecordRow {
                kind: "output_change",
                key: OutputKey::Change { turn, ordinal },
                position: Some((turn as i64, ordinal as i64)),
            })
        }
        RecordCase::ToolOutput((turn, call)) => Some(OutputRecordRow {
            kind: "tool_output",
            key: OutputKey::Tool { turn, call },
            position: None,
        }),
        _ => None,
    }
}

/// Rule — An output row holds at most 256 KiB.
#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures output_record_budget_rule(bytes, fits)))]
pub fn output_row_fits(bytes: usize) -> bool {
    bytes <= 256 * 1024
}

/// What one log entry does to the output index of the current turn.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FoldStep<I> {
    Start,
    Skip,
    Advance(I),
}

/// Rule — A turn start opens a new index, also over an open one. Any other entry advances the open index and is skipped without one.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures output_fold_step_rule(event, index, step)))]
pub fn output_fold_step<I>(event: LogEvent, index: Option<I>) -> FoldStep<I> {
    match (event, index) {
        (LogEvent::TurnStarted(_), _) => FoldStep::Start,
        (_, None) => FoldStep::Skip,
        (_, Some(index)) => FoldStep::Advance(index),
    }
}

/// Rule — The index row comes first, then the change and then the tool.
#[cfg_attr(verus_keep_ghost, verus_spec(rows => ensures output_rows_rule(index, change, tool, rows@)))]
pub fn output_rows<T>(index: T, change: Option<T>, tool: Option<T>) -> Vec<T> {
    let mut rows = vec![index];
    if let Some(change) = change {
        rows.push(change);
    }
    if let Some(tool) = tool {
        rows.push(tool);
    }
    rows
}

/// The stored row of a tool, after its record was decoded.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ToolRow<T> {
    Absent,
    Stored(T),
    Refused,
}

/// Rule — A missing row stays absent, a tool record is returned and any other record is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(stored => ensures stored_tool_row_rule(row, stored)))]
pub fn stored_tool_row<I, C, T>(row: Option<RecordCase<I, C, T>>) -> ToolRow<T> {
    match row {
        None => ToolRow::Absent,
        Some(RecordCase::ToolOutput(tool)) => ToolRow::Stored(tool),
        Some(_) => ToolRow::Refused,
    }
}
