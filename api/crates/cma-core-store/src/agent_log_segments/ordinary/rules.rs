//! Which bounded points prove an answer, an approval or a title.
use crate::agent_log_segments::transcript_materialize::header::{start_matches, Start};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// One position inside the log is the range after its predecessor.
#[cfg_attr(verus_keep_ghost, verus_spec(range => ensures ordinary_point_rule(sequence, last, range)))]
pub fn point_range(sequence: u64, last: u64) -> Option<(u64, u64)> {
    if sequence == 0 || sequence > last {
        None
    } else {
        Some((sequence - 1, sequence))
    }
}

/// The turn starts, answers with text and completes. Each is `None` for another event.
#[cfg_attr(verus_keep_ghost, verus_spec(proved => ensures ordinary_answer_rule(turn, start, text, end, proved)))]
pub fn answer_proved(turn: u64, start: Option<u64>, text: Option<&[u8]>, end: Option<u64>) -> bool {
    let answered = match text {
        Some(text) => !text.is_empty(),
        None => false,
    };
    answered && start == Some(turn) && end == Some(turn)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StoredApproval<'a> {
    pub id: &'a str,
    pub epoch: u64,
    pub request: Option<u64>,
    pub turn: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ApprovalPoint {
    Corrupt,
    Absent,
    Read(u64),
}

/// An approval of an earlier epoch is over. A current one belongs to the active turn.
#[cfg_attr(verus_keep_ghost, verus_spec(point =>
    ensures ordinary_approval_rule(stored, requested, epoch, active, point),
))]
pub fn approval_point(
    stored: &StoredApproval<'_>,
    requested: &str,
    epoch: u64,
    active: Option<u64>,
) -> ApprovalPoint {
    if stored.id != requested || stored.epoch > epoch {
        return ApprovalPoint::Corrupt;
    }
    if stored.epoch < epoch {
        return ApprovalPoint::Absent;
    }
    match stored.request {
        None => ApprovalPoint::Absent,
        Some(request) => {
            if stored.turn == active {
                ApprovalPoint::Read(request)
            } else {
                ApprovalPoint::Corrupt
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct TitleFacts {
    pub turn: u64,
    pub eligible: bool,
    pub completed: bool,
    pub owner: Option<u64>,
    /// The last message, only when the Agent wrote it.
    pub answer: Option<u64>,
    pub end: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TitlePoints {
    Corrupt,
    Absent,
    /// Start, owner message, answer and end.
    Read([u64; 4]),
}

/// Only a completed turn that may name the Agent has the four inputs of a title.
#[cfg_attr(verus_keep_ghost, verus_spec(points => ensures ordinary_title_points_rule(turn, facts, points)))]
pub fn title_points(turn: u64, facts: &TitleFacts) -> TitlePoints {
    if facts.turn != turn {
        return TitlePoints::Corrupt;
    }
    if !facts.eligible || !facts.completed {
        return TitlePoints::Absent;
    }
    match (facts.owner, facts.answer, facts.end) {
        (Some(owner), Some(answer), Some(end)) => TitlePoints::Read([turn, owner, answer, end]),
        _ => TitlePoints::Absent,
    }
}

/// The four rows are the recorded start, an owner message, an answer and the end of the turn.
#[cfg_attr(verus_keep_ghost, verus_spec(proved =>
    ensures ordinary_title_rows_rule(expected, start, texts, end, proved),
))]
pub fn title_proved(
    expected: Start<'_>,
    start: Option<Start<'_>>,
    texts: (Option<&str>, Option<&str>),
    end: Option<u64>,
) -> bool {
    let turn = expected.sequence;
    match start {
        Some(start) => {
            start_matches(expected, start)
                && texts.0.is_some()
                && texts.1.is_some()
                && end == Some(turn)
        }
        None => false,
    }
}
