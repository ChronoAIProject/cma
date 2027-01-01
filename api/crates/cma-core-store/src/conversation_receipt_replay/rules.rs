#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiptState {
    Exact,
    Missing,
    Conflicting,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReceiptRow {
    pub observed: u64,
    pub expected: u64,
    pub content_matches: bool,
}

// Rule — The captured receipt must end at the authoritative head and cover the complete row count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == receipt_tail_rule(head, tail, observed_count, receipt_count)))]
pub fn receipt_tail_matches(
    head: u64,
    tail: Option<u64>,
    observed_count: usize,
    receipt_count: usize,
) -> bool {
    tail == Some(head) && observed_count == receipt_count
}

// Rule — Include every row at or after the original captured first sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == receipt_scan_rule(sequence, first)))]
pub fn receipt_includes(sequence: u64, first: u64) -> bool {
    sequence >= first
}

// Rule — A different sequence is absent evidence, while changed content at the same sequence conflicts.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_row_rule(row, result)))]
pub fn receipt_row(row: ReceiptRow) -> ReceiptState {
    if row.observed != row.expected {
        return ReceiptState::Missing;
    }
    if !row.content_matches {
        return ReceiptState::Conflicting;
    }
    ReceiptState::Exact
}

// Rule — Preserve the first refusal while comparing subsequent receipt rows.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_progress_rule(prior, row, result)))]
pub fn receipt_progress(prior: ReceiptState, row: ReceiptRow) -> ReceiptState {
    match prior {
        ReceiptState::Exact => receipt_row(row),
        refused => refused,
    }
}

// Rule — Read the Agent by its exact requested primary key.
#[cfg_attr(verus_keep_ghost, verus_spec(query => ensures receipt_agent_query_rule(agent, query)))]
pub fn receipt_agent_query(agent: &str) -> (&'static str, &str) {
    ("_id", agent)
}

// Rule — A segmented log proves its own publication. Every other log needs the exact published Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures receipt_agent_holds_rule(segmented, same, holds)))]
pub fn receipt_agent_holds(segmented: bool, same: bool) -> bool {
    segmented || same
}

// Rule — A publication that dispatched a command needs the stored command with this dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures receipt_command_holds_rule(stored, holds)))]
pub fn receipt_command_holds(stored: Option<bool>) -> bool {
    match stored {
        Some(same) => same,
        None => false,
    }
}

// Rule — The record of a segmented publication must name this Agent and these rows.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures receipt_record_holds_rule(same_agent, same_rows, holds)))]
pub fn receipt_record_holds(same_agent: bool, same_rows: bool) -> bool {
    same_agent && same_rows
}
