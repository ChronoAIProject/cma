//! Decide how one publication reads the history of its Agent: for whom, how far, and what it may reuse.
use crate::{
    agent_log_segments::writer_plan::capacity::AppendCapacity,
    agent_worker_transaction::retry_audit::telemetry::rules::{ReadDecision, WorkerStep},
};
use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind},
    status::AgentStatus,
    OpExecPhase,
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The purpose of one history read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryReader {
    /// A connection is reconciled with its conversation.
    Conversation,
    /// The publication settles a log that reached its normal capacity.
    Settlement(MajorOpKind),
    Publication(MajorOpKind),
    Other,
}

/// What the publication asks of the end of the log.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarkerNeed {
    /// The last entry must be known.
    pub last: bool,
    /// The same failure is recorded again without a new entry.
    pub repeat: bool,
}

/// The type and the step of the only entry of a publication.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct LoggedStep<'a> {
    pub kind: Option<&'a str>,
    pub step: Option<&'a str>,
}

/// A publication that may record the first failed close of a Stop.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct CloseFailure<'a> {
    pub ordinary: bool,
    /// The switch that repeats one marker instead of a new entry.
    pub single_marker: bool,
    pub current: AgentStatus,
    pub next: AgentStatus,
    pub holds_stop: bool,
    pub same_lease: bool,
    pub entries: u64,
    pub limit: u64,
    pub changes_worktree: bool,
    pub writes_event: bool,
    pub space: AppendCapacity,
    pub logged: Option<LoggedStep<'a>>,
}

/// Whether a read may use the kept summary.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoundedRead {
    pub selected: bool,
    pub bounded: bool,
}

/// How the history is read, or why the whole log is needed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryRead {
    Kept,
    Complete(ReadDecision),
}

// Rule — A publication works for the stored Agent operation that its holder has under this very fence, with a set first fence that is not above it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_operation_rule(*lease, holder, fence, result)))]
pub fn publication_operation(
    lease: &LeaseObservation<'_>,
    holder: &str,
    fence: u64,
) -> Option<MajorOpKind> {
    if lease.id == ""
        || holder == ""
        || lease.owner != holder
        || lease.fence != fence
        || lease.origin == 0
        || lease.origin > fence
    {
        return None;
    }
    match lease.kind {
        MajorOpKind::StartAgent
        | MajorOpKind::Turn
        | MajorOpKind::StopAgent
        | MajorOpKind::RestartAgent
        | MajorOpKind::DeleteAgent => Some(lease.kind),
        _ => None,
    }
}

// Rule — A repeated cleanup or an observed marker needs the last entry, and without a new entry it only repeats the failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_marker_rule(cleanup, marked, entries, result)))]
pub fn marker_need(cleanup: bool, marked: bool, entries: usize) -> MarkerNeed {
    let last = cleanup || marked;
    MarkerNeed {
        last,
        repeat: last && entries == 0,
    }
}

// Rule — A reconciled connection reads for its conversation; a full log without a marker or with its exact failure is settled by its operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_reader_rule(reconciles, need, marked, full, operation, result)))]
pub fn history_reader(
    reconciles: bool,
    need: MarkerNeed,
    marked: bool,
    full: bool,
    operation: Option<MajorOpKind>,
) -> HistoryReader {
    if reconciles {
        return HistoryReader::Conversation;
    }
    match operation {
        Some(kind) if need.last && !marked || full => HistoryReader::Settlement(kind),
        Some(kind) => HistoryReader::Publication(kind),
        None => HistoryReader::Other,
    }
}

// Rule — A holder keeps a Stop only while it executes the operation under this very fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_stop_rule(lease, holder, fence, result)))]
pub fn holds_stop(lease: Option<LeaseObservation<'_>>, holder: &str, fence: u64) -> bool {
    match lease {
        Some(lease) => {
            matches!(lease.kind, MajorOpKind::StopAgent)
                && matches!(lease.phase, OpExecPhase::Executing)
                && lease.fence == fence
                && lease.owner == holder
        }
        None => false,
    }
}

// Rule — Without the single marker, the first failed close is one entry in the normal space that changes nothing but the log of the stopping Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_close_failure_rule(failure, result)))]
pub fn first_close_failure(failure: CloseFailure<'_>) -> bool {
    let failed_close = match failure.logged {
        Some(LoggedStep {
            kind: Some(kind),
            step: Some(step),
        }) => kind == "work_step_failed" && step == "close_process",
        _ => false,
    };
    failure.ordinary
        && !failure.single_marker
        && matches!(failure.current, AgentStatus::Stopping)
        && matches!(failure.next, AgentStatus::Stopping)
        && failure.holds_stop
        && failure.same_lease
        && failure.entries < failure.limit
        && !failure.changes_worktree
        && !failure.writes_event
        && matches!(failure.space, AppendCapacity::Normal)
        && failed_close
}

// Rule — A close retry is the first or the same repeated failure of a Stop that its holder still executes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_close_retry_rule(ordinary, reader, status, holds, first, same_marker, result)))]
pub fn close_retry(
    ordinary: bool,
    reader: HistoryReader,
    status: AgentStatus,
    holds: bool,
    first: bool,
    same_marker: bool,
) -> bool {
    ordinary
        && matches!(reader, HistoryReader::Publication(MajorOpKind::StopAgent))
        && matches!(status, AgentStatus::Stopping)
        && holds
        && (first || same_marker)
}

// Rule — Only an ordinary read of an Agent with bounded logs is selected, and it is bounded only while the switch is on.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_bounded_rule(ordinary, retry, enabled, bounded_log, result)))]
pub fn bounded_read(ordinary: bool, retry: bool, enabled: bool, bounded_log: bool) -> BoundedRead {
    let selected = ordinary && (retry || enabled) && bounded_log;
    BoundedRead {
        selected,
        bounded: enabled && selected,
    }
}

// Rule — An aborted attempt is used again only for the same Agent, the same stored proof and the same purpose.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_reuse_rule(same_agent, same_proof, same_reader, result)))]
pub fn reuses_attempt(same_agent: bool, same_proof: bool, same_reader: bool) -> bool {
    same_agent && same_proof && same_reader
}

// Rule — The kept summary serves a bounded first failure or a repetition after a recent audit; every complete read names its reason. The audit is asked only for a bounded repetition.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires recent.requires(()), !(recent.ensures((), true) && recent.ensures((), false)),
    ensures publication_read_rule(ordinary, first, repeat, recent, enabled, read, result),
))]
pub fn history_read<F: FnOnce() -> bool>(
    ordinary: bool,
    first: bool,
    repeat: bool,
    recent: F,
    enabled: bool,
    read: BoundedRead,
) -> HistoryRead {
    if read.bounded && (first || repeat && recent()) {
        HistoryRead::Kept
    } else if !ordinary || !repeat && !first {
        HistoryRead::Complete(ReadDecision::FullRequired)
    } else if !enabled {
        HistoryRead::Complete(ReadDecision::FlagDisabled)
    } else if !read.selected {
        HistoryRead::Complete(ReadDecision::CohortExcluded)
    } else {
        HistoryRead::Complete(ReadDecision::AuditDue)
    }
}

// Rule — A proved read is a conflict only when a repeated close retry finds another last entry than its marker.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_proof_rule(retry, marked, same_marker, result)))]
pub fn proof_decision(retry: bool, marked: bool, same_marker: bool) -> ReadDecision {
    if retry && marked && !same_marker {
        ReadDecision::MarkerConflict
    } else {
        ReadDecision::Proof
    }
}

// Rule — Name the work that a read is diagnosed under.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_label_rule(reader, result)))]
pub fn work_label(reader: HistoryReader) -> &'static str {
    match reader {
        HistoryReader::Settlement(_) => "capacity_settlement",
        HistoryReader::Conversation => "conversation_publication",
        HistoryReader::Publication(_) | HistoryReader::Other => "worker_publication",
    }
}

// Rule — Only a settlement counts its step as a capacity settlement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_step_rule(reader, step, result)))]
pub fn audit_step(reader: HistoryReader, step: &str) -> WorkerStep<'_> {
    match reader {
        HistoryReader::Settlement(_) => WorkerStep::CapacitySettlement(step),
        HistoryReader::Conversation | HistoryReader::Publication(_) | HistoryReader::Other => {
            WorkerStep::Other(step)
        }
    }
}

// Rule — The last entry is kept only when it is needed and stands at the head of the Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_last_rule(need, sequence, head, result)))]
pub fn is_last_entry(need: MarkerNeed, sequence: u64, head: u64) -> bool {
    need.last && sequence == head
}

// Rule — A complete audit is counted once.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_audit_rule(audited, counted, result)))]
pub fn counts_audit(audited: bool, counted: bool) -> bool {
    audited && !counted
}
