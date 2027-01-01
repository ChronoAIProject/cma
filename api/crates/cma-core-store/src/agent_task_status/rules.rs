//! Decide which log evidence the task status of an Agent needs.
use cma_sandbox_domain::status::AgentStatus;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The last task event of an Agent, with its turn when it completed one.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LatestEvent {
    pub sequence: u64,
    pub completed: Option<u64>,
}

/// The open interval of the log in which a gap still belongs to a completed turn.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GapRange {
    pub after: u64,
    pub before: u64,
}

/// What one evidence column of a batch row holds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EvidenceSize {
    Absent,
    Fits,
    Large,
    Unreadable,
}

/// How the status of one batch row is read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowRead {
    Decode,
    Sequential,
    Refuse,
}

// Rule — Only a Ready Agent needs the log for its status; the activity of an Agent always needs it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures task_evidence_needed_rule(status, activity, result)))]
pub fn evidence_needed(status: AgentStatus, activity: bool) -> bool {
    activity || matches!(status, AgentStatus::Ready)
}

// Rule — A gap counts only behind the start of a completed turn and before its completion, which lies within the head.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures task_gap_range_rule(latest, head, result)))]
pub fn completed_turn(latest: Option<LatestEvent>, head: u64) -> Option<GapRange> {
    match latest {
        Some(LatestEvent {
            sequence,
            completed: Some(turn),
        }) if sequence <= head => Some(GapRange {
            after: turn,
            before: sequence,
        }),
        _ => None,
    }
}

// Rule — The first column that is large or unreadable decides: a large one is read alone, an unreadable one refuses the row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures task_row_read_rule(latest, gap, pending, result)))]
pub fn row_read(latest: EvidenceSize, gap: EvidenceSize, pending: EvidenceSize) -> RowRead {
    match (column_read(latest), column_read(gap), column_read(pending)) {
        (RowRead::Decode, RowRead::Decode, last) => last,
        (RowRead::Decode, second, _) => second,
        (first, _, _) => first,
    }
}

// Rule — An absent or small column can be decoded, a large one is read alone, and an unreadable one is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures task_column_rule(size, result)))]
pub fn column_read(size: EvidenceSize) -> RowRead {
    match size {
        EvidenceSize::Absent | EvidenceSize::Fits => RowRead::Decode,
        EvidenceSize::Large => RowRead::Sequential,
        EvidenceSize::Unreadable => RowRead::Refuse,
    }
}

/// The event kinds that can answer a task status read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum TaskEvent {
    Created,
    Started,
    Completed,
    Failed,
    Interrupted,
    Gap,
    Other,
}

// Rule — Task history belongs to the requested Agent. A gap read accepts only a gap strictly inside its requested interval.
#[cfg_attr(verus_keep_ghost, verus_spec(kept => ensures selected_task_entry_rule(asked, stored, sequence, event, gap, kept)))]
pub fn selected_task_entry(
    asked: &str,
    stored: &str,
    sequence: u64,
    event: TaskEvent,
    gap: Option<GapRange>,
) -> bool {
    asked == stored
        && match gap {
            None => !matches!(event, TaskEvent::Other),
            Some(gap) => {
                matches!(event, TaskEvent::Gap) && gap.after < sequence && sequence < gap.before
            }
        }
}

// Rule — Task status takes the highest sequence that matches its filter.
#[cfg_attr(verus_keep_ghost, verus_spec(order => ensures task_history_order_rule(order)))]
pub fn task_history_order() -> i32 {
    -1
}
