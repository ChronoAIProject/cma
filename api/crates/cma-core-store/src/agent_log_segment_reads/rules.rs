//! Which rows, turns and pages a captured segmented log may return.

use crate::agent_log_segments::{
    answer::rules::{message_turn, MessageEvidence},
    transcript_materialize::header::Ending,
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The stored Agent must satisfy the caller's exact relation to the authorized one.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    requires forall |left: &'a A, right: &'a A| #[trigger] permits.requires((left, right)),
    ensures segment_snapshot_admission_rule(expected, current, permits, admitted),
))]
pub fn admits_snapshot<'a, A, F: Fn(&'a A, &'a A) -> bool>(
    expected: &'a A,
    current: &'a A,
    permits: F,
) -> bool {
    permits(expected, current)
}

/// A range binds the same Agent at the same last position.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures segment_range_source_rule(stored, expected, same)))]
pub fn same_range_source(stored: (&str, u64), expected: (&str, u64)) -> bool {
    stored.0 == expected.0 && stored.1 == expected.1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RangePlan {
    Conflict,
    Invalid,
    Read { through: u64, limit: u16 },
}

/// A range is cut at the captured head and must still fit one bounded read.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures segment_range_plan_rule(after, through, head, plan)))]
pub fn range_plan(after: u64, through: u64, head: u64) -> RangePlan {
    let through = if through < head { through } else { head };
    if through < after {
        return RangePlan::Conflict;
    }
    let count = through - after;
    if count > u16::MAX as u64 {
        return RangePlan::Invalid;
    }
    RangePlan::Read {
        through,
        limit: if count == 0 { 1 } else { count as u16 },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SelectedHistory<'a, H> {
    Conflict,
    Legacy,
    Paged,
    Read(&'a H),
}

/// A changed log is refused first, a legacy log is left to its own reader, and a long one needs pages.
#[cfg_attr(verus_keep_ghost, verus_spec(history => ensures segment_selected_history_rule(segmented, head, expected, maximum, history)))]
pub fn selected_history<H>(
    segmented: Option<&H>,
    head: u64,
    expected: u64,
    maximum: u64,
) -> SelectedHistory<'_, H> {
    if head != expected {
        return SelectedHistory::Conflict;
    }
    match segmented {
        None => SelectedHistory::Legacy,
        Some(_) if head > maximum => SelectedHistory::Paged,
        Some(segmented) => SelectedHistory::Read(segmented),
    }
}

/// A selected row is retained until the caller's result is complete.
#[cfg_attr(verus_keep_ghost, verus_spec(retained =>
    requires done.requires(()),
    ensures segment_retained_row_rule(selected, done, retained),
))]
pub fn retains_row<F: FnOnce() -> bool>(selected: bool, done: F) -> bool {
    selected && !done()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PageRow {
    Exceeded,
    Full,
    Keep(usize),
}

/// A page ends before the row that does not fit. A single row larger than the page is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(row => ensures segment_page_row_rule(rows, used, size, maximum, row)))]
pub fn page_row(rows: usize, used: usize, size: usize, maximum: usize) -> PageRow {
    let separator: usize = if rows == 0 { 0 } else { 1 };
    if used <= maximum && separator <= maximum - used && size <= maximum - used - separator {
        PageRow::Keep(used + separator + size)
    } else if rows == 0 {
        PageRow::Exceeded
    } else {
        PageRow::Full
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PreviewEnd<R> {
    Expired,
    Exceeded,
    Answered(R),
}

/// An expired or full read has no preview. Every other result is returned unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(end =>
    requires forall |result: &R| #[trigger] exceeded.requires((result,)),
    ensures segment_preview_end_rule(result, exceeded, end),
))]
pub fn preview_end<R, F: Fn(&R) -> bool>(result: Option<R>, exceeded: F) -> PreviewEnd<R> {
    match result {
        None => PreviewEnd::Expired,
        Some(result) => {
            if exceeded(&result) {
                PreviewEnd::Exceeded
            } else {
                PreviewEnd::Answered(result)
            }
        }
    }
}

/// The newest rows that are not searched yet, at most 32 of them.
#[cfg_attr(verus_keep_ghost, verus_spec(first => ensures segment_preview_rows_rule(through, first)))]
pub fn preview_rows(through: u64) -> Option<u64> {
    if through == 0 {
        None
    } else if through > 32 {
        Some(through - 31)
    } else {
        Some(1)
    }
}

/// The reply row belongs to the Agent of the source, and its stored message names the earlier turn.
#[cfg_attr(verus_keep_ghost, verus_spec(turn => ensures segment_preview_message_rule(author, agent, sequence, evidence, turn)))]
pub fn preview_message(
    author: &str,
    agent: &str,
    sequence: u64,
    evidence: Option<MessageEvidence>,
) -> Option<u64> {
    if author == agent {
        message_turn(sequence, evidence)
    } else {
        None
    }
}

/// The stored turn holds this message between its first answer and its end.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures segment_preview_turn_rule(turn, message, recorded, first_answer, end, holds)))]
pub fn preview_turn(
    turn: u64,
    message: u64,
    recorded: u64,
    first_answer: Option<u64>,
    end: Option<u64>,
) -> bool {
    recorded == turn
        && match end {
            Some(end) => end > message,
            None => true,
        }
        && match first_answer {
            Some(first) => first <= message,
            None => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct TurnEnd<'a> {
    pub turn: u64,
    pub at: &'a str,
    pub ending: Ending<'a>,
}

/// An active turn is the active turn of the projection. Any other outcome has its exact terminal
/// row; a completed source with lost frames is the only failure that ends in a completion.
#[cfg_attr(verus_keep_ghost, verus_spec(proved => ensures segment_preview_outcome_rule(
    turn, active, recorded, observed, source_completed, lost_frames, proved)))]
pub fn preview_outcome(
    turn: u64,
    active: Option<u64>,
    recorded: Option<TurnEnd<'_>>,
    observed: Option<TurnEnd<'_>>,
    source_completed: bool,
    lost_frames: u64,
) -> bool {
    let (recorded, observed) = match (recorded, observed) {
        (None, None) => {
            return match active {
                Some(active) => active == turn,
                None => false,
            }
        }
        (Some(recorded), Some(observed)) => (recorded, observed),
        _ => return false,
    };
    if observed.turn != turn || observed.at != recorded.at {
        return false;
    }
    match (recorded.ending, observed.ending) {
        (Ending::Completed, Ending::Completed) | (Ending::Interrupted, Ending::Interrupted) => true,
        (Ending::Failed { .. }, Ending::Completed) => source_completed && lost_frames > 0,
        (
            Ending::Failed { class, detail },
            Ending::Failed {
                class: observed_class,
                detail: observed_detail,
            },
        ) => !source_completed && class == observed_class && detail == observed_detail,
        _ => false,
    }
}

/// A turn is visible when it starts inside the authorized prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(visible => ensures segment_visible_turn_rule(turn, watermark, visible)))]
pub fn visible_turn(turn: u64, watermark: u64) -> bool {
    turn <= watermark
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum TurnRows {
    Corrupt,
    Exceeded,
    Read { end: u64, rows: u64 },
}

/// A complete transcript reads every visible turn whole and at most the compatibility rows in all.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures segment_turn_rows_rule(rows, turn, owner, ending, watermark, maximum, result)))]
pub fn turn_rows(
    rows: u64,
    turn: u64,
    owner: Option<u64>,
    ending: Option<u64>,
    watermark: u64,
    maximum: u64,
) -> TurnRows {
    if let Some(owner) = owner {
        if owner > watermark {
            return TurnRows::Corrupt;
        }
    }
    let end = visible_end(ending, watermark);
    if turn == 0 || end < turn {
        return TurnRows::Corrupt;
    }
    if rows >= maximum || end - turn >= maximum - rows {
        return TurnRows::Exceeded;
    }
    TurnRows::Read {
        end,
        rows: rows + (end - turn) + 1,
    }
}

/// The end of a turn inside the authorized prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures segment_visible_end_rule(ending, watermark, end)))]
pub fn visible_end(ending: Option<u64>, watermark: u64) -> u64 {
    match ending {
        Some(ending) if ending < watermark => ending,
        _ => watermark,
    }
}

/// The bytes one more turn may use, after its separator.
#[cfg_attr(verus_keep_ghost, verus_spec(room => ensures segment_turn_allowance_rule(used, turns, maximum, room)))]
pub fn turn_allowance(used: usize, turns: usize, maximum: usize) -> Option<usize> {
    let separator: usize = if turns == 0 { 0 } else { 1 };
    if used > maximum || separator > maximum - used {
        return None;
    }
    Some(maximum - used - separator)
}

/// The authorized end of a page. An export always covers the complete captured log.
#[cfg_attr(verus_keep_ghost, verus_spec(watermark => ensures segment_page_watermark_rule(requested, head, export, watermark)))]
pub fn page_watermark(requested: Option<u64>, head: u64, export: bool) -> Option<u64> {
    match requested {
        None => Some(head),
        Some(through) if through == head => Some(head),
        Some(through) if through < head && !export => Some(through),
        Some(_) => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PageAgent {
    Unchanged,
    Later,
    Conflict,
}

/// Only a later log may differ from the authorized Agent, and never for an export.
#[cfg_attr(verus_keep_ghost, verus_spec(agent =>
    requires forall |left: &'a A, right: &'a A| #[trigger] equal.requires((left, right)),
        forall |value: &'a A| #[trigger] last.requires((value,)),
    ensures segment_page_agent_rule(stored, authorized, equal, last, export, agent),
))]
pub fn page_agent<'a, A, F: Fn(&'a A, &'a A) -> bool, G: Fn(&'a A) -> u64>(
    stored: &'a A,
    authorized: &'a A,
    equal: F,
    last: G,
    export: bool,
) -> PageAgent {
    if equal(stored, authorized) {
        return PageAgent::Unchanged;
    }
    if export {
        return PageAgent::Conflict;
    }
    let current = last(stored);
    let captured = last(authorized);
    if current <= captured {
        PageAgent::Conflict
    } else {
        PageAgent::Later
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct PageSpan {
    pub after: u64,
    pub end: u64,
    pub through: u64,
    pub continued: bool,
}

/// A page starts inside its visible turn and reads at most the requested rows of it.
#[cfg_attr(verus_keep_ghost, verus_spec(span => ensures segment_page_span_rule(turn, owner, ending, watermark, requested, limit, span)))]
pub fn page_span(
    turn: u64,
    owner: Option<u64>,
    ending: Option<u64>,
    watermark: u64,
    requested: Option<u64>,
    limit: u16,
) -> Option<PageSpan> {
    if turn == 0 || turn > watermark {
        return None;
    }
    if let Some(owner) = owner {
        if owner > watermark {
            return None;
        }
    }
    let first = turn - 1;
    let after = match requested {
        Some(after) => after,
        None => first,
    };
    let end = visible_end(ending, watermark);
    if after < first || after >= end {
        return None;
    }
    let rows = limit as u64;
    Some(PageSpan {
        after,
        end,
        through: if rows < end - after {
            after + rows
        } else {
            end
        },
        continued: after != first,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PageNext {
    Exceeded,
    Rows(u64),
    Turn,
}

/// The next page continues after the last admitted row, or with the next turn after the last one.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures segment_page_next_rule(after, admitted, end, next)))]
pub fn page_next(after: u64, admitted: u64, end: u64) -> PageNext {
    if admitted == 0 {
        PageNext::Exceeded
    } else if after < end && admitted < end - after {
        PageNext::Rows(after + admitted)
    } else {
        PageNext::Turn
    }
}

/// The next stored turn starts later and names the previous one.
#[cfg_attr(verus_keep_ghost, verus_spec(follows => ensures segment_turn_order_rule(turn, previous, after, follows)))]
pub fn turn_follows(turn: u64, previous: Option<u64>, after: u64) -> bool {
    turn > after
        && match previous {
            Some(previous) => after != 0 && previous == after,
            None => after == 0,
        }
}

/// Without a next turn the projection must not know a later one.
#[cfg_attr(verus_keep_ghost, verus_spec(last => ensures segment_last_turn_rule(latest, after, last)))]
pub fn last_turn(latest: Option<u64>, after: u64) -> bool {
    match latest {
        Some(latest) => latest <= after,
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsageSource {
    Legacy,
    Captured,
}

/// Only a segmented log has a projection that holds its usage.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures segment_usage_source_rule(segmented, source)))]
pub fn usage_source(segmented: bool) -> UsageSource {
    if segmented {
        UsageSource::Captured
    } else {
        UsageSource::Legacy
    }
}
