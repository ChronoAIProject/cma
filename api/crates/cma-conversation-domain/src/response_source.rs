//! Whether the rows of one turn, or a kept copy of them, can supply a response.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("response_source_spec.rs");

/// The most rows of a turn that supply a response without pages.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_RESPONSE_ROWS: usize = 200;
/// The most finished reads that one kept output remembers.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_COVERED_READS: usize = 64;

/// How a kept output may serve a read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputMemoUse {
    /// Read the source and keep nothing of the old copy.
    Miss,
    /// Open the source and compare it with the copy first.
    Compare,
    /// Serve the read from the copy.
    Serve,
}

// Rule — A response source ends at the captured head and holds the requested turn.
#[cfg_attr(verus_keep_ghost, verus_spec(current =>
    ensures response_source_rule(turn, source_turn, through, head, current),
))]
pub fn response_source_is_current(
    turn: Option<u64>,
    source_turn: Option<u64>,
    through: u64,
    head: u64,
) -> bool {
    through == head && source_turn == turn
}

// Rule — A response starts with the start row of its turn, which names the model, and fits the row limit.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures response_start_rule(turn, first, rows, valid),
))]
pub fn valid_response_start(turn: u64, first: Option<(u64, bool)>, rows: usize) -> bool {
    match first {
        Some((sequence, starts)) => rows <= MAX_RESPONSE_ROWS && sequence == turn && starts,
        None => false,
    }
}

// Rule — The rows of a response follow each other from the start of the turn, for one Agent and up to the captured head.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures response_row_rule(turn, offset, sequence, through, same_agent, valid),
))]
pub fn valid_response_row(
    turn: u64,
    offset: u64,
    sequence: u64,
    through: u64,
    same_agent: bool,
) -> bool {
    same_agent && turn.checked_add(offset) == Some(sequence) && sequence <= through
}

// Rule — A response ends at the captured head, or at the start row of a later turn.
#[cfg_attr(verus_keep_ghost, verus_spec(ends =>
    ensures response_end_rule(turn, last, through, starts_turn, ends),
))]
pub fn response_ends(turn: u64, last: u64, through: u64, starts_turn: bool) -> bool {
    last == through || (last > turn && starts_turn)
}

// Rule — A kept output serves only its own command binding. A bound read must be covered already. An uncovered unbound read is compared with the source first.
#[cfg_attr(verus_keep_ghost, verus_spec(serves =>
    ensures output_memo_rule(same_binding, bound, covered, serves),
))]
pub fn output_memo_use(same_binding: bool, bound: bool, covered: Option<bool>) -> OutputMemoUse {
    if !same_binding {
        return OutputMemoUse::Miss;
    }
    match covered {
        Some(true) => OutputMemoUse::Serve,
        _ if bound => OutputMemoUse::Miss,
        Some(false) => OutputMemoUse::Compare,
        None => OutputMemoUse::Serve,
    }
}

// Rule — A finished read is remembered while its copy is complete and has a free place.
#[cfg_attr(verus_keep_ghost, verus_spec(remembers =>
    ensures covered_read_rule(complete, held, remembers),
))]
pub fn remembers_covered_read(complete: bool, held: usize) -> bool {
    complete && held < MAX_COVERED_READS
}
