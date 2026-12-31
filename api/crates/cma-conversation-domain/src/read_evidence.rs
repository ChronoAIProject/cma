//! Which log rows prove a final answer or the text that a full log left behind.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("read_evidence_spec.rs");

/// Why the rows of a turn do not prove a final answer.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnswerTurnRefusal {
    NotFound,
    TooLong,
}

/// What a row after the answer says about it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnswerSearchStep {
    Completed,
    LaterMessage,
    Broken,
    Continue,
}

/// A row after the text that a full log left behind.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FullLogRow {
    /// Usage or the state of the first message.
    Fact,
    /// The turn failed because the log is full.
    CapacityFailure {
        turn: u64,
    },
    /// The running Agent failed. The flag says whether both rows have the same time.
    AgentFailed {
        same_time: bool,
    },
    Other,
}

/// What a row after the retained text says about its failure.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FullLogStep {
    Continue,
    Failed,
    Settled { failure: u64 },
    Invalid,
}

// Rule — A row proves something only at the requested position, for the same Agent and with a readable time.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures read_row_rule(requested, sequence, same_agent, dated, valid),
))]
pub fn valid_read_row(requested: u64, sequence: u64, same_agent: bool, dated: bool) -> bool {
    sequence == requested && same_agent && dated
}

// Rule — A row uses up its own size of the read budget. A row that is larger than the rest is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(rest =>
    ensures read_budget_rule(budget, size, rest),
))]
pub fn remaining_read_budget(budget: usize, size: usize) -> Option<usize> {
    budget.checked_sub(size)
}

// Rule — A search ends at the head of the log or after its own number of rows. It also tells whether the log goes on.
#[cfg_attr(verus_keep_ghost, verus_spec(window =>
    ensures evidence_window_rule(after, head, rows, window),
))]
pub fn evidence_window(after: u64, head: u64, rows: u64) -> (u64, bool) {
    let last = after.saturating_add(rows);
    if head > last {
        (last, true)
    } else {
        (head, false)
    }
}

// Rule — An answer lies after the start and before the end of its turn, and the turn is not longer than the read limit.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures answer_turn_rule(turn, answer, end, most, accepted),
))]
pub fn accept_answer_turn(
    turn: u64,
    answer: u64,
    end: u64,
    most: u64,
) -> Result<(), AnswerTurnRefusal> {
    if turn == 0 || turn >= answer || answer >= end {
        return Err(AnswerTurnRefusal::NotFound);
    }
    if end - turn > most {
        return Err(AnswerTurnRefusal::TooLong);
    }
    Ok(())
}

// Rule — A message is final when its turn completes before another message follows. Any other end of the turn proves nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures answer_search_rule(completes, message, breaks, followed, step),
))]
pub fn answer_search_step(
    completes: bool,
    message: bool,
    breaks: bool,
    followed: bool,
) -> AnswerSearchStep {
    if completes && !followed {
        AnswerSearchStep::Completed
    } else if message {
        AnswerSearchStep::LaterMessage
    } else if breaks {
        AnswerSearchStep::Broken
    } else {
        AnswerSearchStep::Continue
    }
}

// Rule — Retained text is not empty and belongs to a turn of the same Agent that was open when the log became full, before the head.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures retained_prefix_rule(empty, closed, foreign, turn, after, head, valid),
))]
pub fn valid_retained_prefix(
    empty: bool,
    closed: bool,
    foreign: bool,
    turn: u64,
    after: u64,
    head: u64,
) -> bool {
    !empty && !closed && !foreign && turn <= after && after < head
}

// Rule — Only usage and first-message facts stand between the retained text and the capacity failure of its turn. The Agent fails in the next row at the same time.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures full_log_failure_rule(failure, turn, sequence, row, step),
))]
pub fn full_log_failure_step(
    failure: Option<u64>,
    turn: u64,
    sequence: u64,
    row: FullLogRow,
) -> FullLogStep {
    match (failure, row) {
        (None, FullLogRow::Fact) => FullLogStep::Continue,
        (None, FullLogRow::CapacityFailure { turn: failed }) if failed == turn => {
            FullLogStep::Failed
        }
        (Some(failure), FullLogRow::AgentFailed { same_time: true })
            if failure.checked_add(1) == Some(sequence) =>
        {
            FullLogStep::Settled { failure }
        }
        _ => FullLogStep::Invalid,
    }
}
