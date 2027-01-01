//! Decide when an acknowledged Stop of an Agent may be settled, and what its settlement writes.
use cma_kit_mongo::guarded::{FenceCheck, PreemptionOutcome, TransitionOutcome};
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::{AgentStatus, WorktreeStatus},
};

use crate::{
    agent_control_attempt::rules::Completion,
    sandbox_transactions::stop_settlement::StopWriteOverflow,
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What a worker publication does with the budget of the turn.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopBudget {
    Unchanged,
    Refused,
    Settle,
}

/// The Agent, its lease and its parents as the settlement of a Stop is asked for.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StopRequest<'a> {
    pub reason: Option<&'a str>,
    pub operation: MajorOpKind,
    pub phase: OpExecPhase,
    pub status: AgentStatus,
    pub active_turn: Option<u64>,
    pub authorized: bool,
}

/// The two reasons whose Stop leaves an acknowledgement of the runtime.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct StopReasons<'a> {
    pub owner: &'a str,
    pub binding_retired: &'a str,
}

/// The revisions of the three parents of an Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ParentRevisions {
    pub sandbox: u64,
    pub workspace: u64,
    pub worktree: u64,
}

/// The revision of the stopped Agent and the place of its last entry.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopNumbers {
    Next { revision: u64, entry: u64 },
    RevisionFull,
    LogFull,
}

/// What the publication of the last entry means for the settlement.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StopLog<E> {
    Written,
    Missing,
    Superseded,
    Failed(E),
}

/// What the caller of a settlement gets, or what it has to read first.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum StopEnd<W, E, P> {
    Answer(TransitionOutcome),
    ReadBack { write: W, at: P },
    Unconfirmed(E),
}

// Rule — A publication that ends a turn settles its budget only with authorized parents and the reply of an owner Stop.
#[cfg_attr(verus_keep_ghost, verus_spec(budget =>
    requires receipt.requires(()), forall |yes: bool| !(#[trigger] receipt.ensures((), yes) && receipt.ensures((), !yes)),
    ensures stop_budget_rule(interrupts, parents, receipt, budget),
))]
pub fn stop_budget<F: FnOnce() -> bool>(interrupts: bool, parents: bool, receipt: F) -> StopBudget {
    if !interrupts {
        return StopBudget::Unchanged;
    }
    if parents && receipt() {
        StopBudget::Settle
    } else {
        StopBudget::Refused
    }
}

// Rule — Only the executing Stop of a stopping Agent outside a turn is settled, for its owner or its retired binding, with authorized parents, the reply to this Stop and a readable time.
#[cfg_attr(verus_keep_ghost, verus_spec(settles =>
    ensures owner_stop_request_rule(request, reasons, answered, completed_at, settles)))]
pub fn stop_settles(
    request: StopRequest<'_>,
    reasons: StopReasons<'_>,
    answered: bool,
    completed_at: Option<u64>,
) -> bool {
    let Some(reason) = request.reason else {
        return false;
    };
    (reason == reasons.owner || reason == reasons.binding_retired)
        && matches!(request.operation, MajorOpKind::StopAgent)
        && matches!(request.phase, OpExecPhase::Executing)
        && matches!(request.status, AgentStatus::Stopping)
        && request.active_turn.is_none()
        && request.authorized
        && answered
        && completed_at.is_some()
}

// Rule — A fence that is no longer current ends the settlement with its own answer.
#[cfg_attr(verus_keep_ghost, verus_spec(refused => ensures owner_stop_fence_rule(check, refused)))]
pub fn stop_fence(check: FenceCheck) -> Option<TransitionOutcome> {
    match check {
        FenceCheck::Current => None,
        FenceCheck::StaleFence => Some(TransitionOutcome::StaleFence),
        FenceCheck::Superseded => Some(TransitionOutcome::Superseded),
    }
}

// Rule — The Agent, its three parents and its runtime are still the ones that answered the Stop.
#[cfg_attr(verus_keep_ghost, verus_spec(kept =>
    requires runtime.requires(()), forall |yes: bool| !(#[trigger] runtime.ensures((), yes) && runtime.ensures((), !yes)),
    ensures owner_stop_parents_rule(same_agent, current, observed, runtime, kept),
))]
pub fn stop_parents_kept<F: FnOnce() -> bool>(
    same_agent: bool,
    current: ParentRevisions,
    observed: ParentRevisions,
    runtime: F,
) -> bool {
    same_agent
        && current.sandbox == observed.sandbox
        && current.workspace == observed.workspace
        && current.worktree == observed.worktree
        && runtime()
}

// Rule — The stopped Agent has the next revision, and its last entry the next place in the log.
#[cfg_attr(verus_keep_ghost, verus_spec(numbers => ensures owner_stop_numbers_rule(revision, last, numbers)))]
pub fn stop_numbers(revision: u64, last: u64) -> StopNumbers {
    let Some(revision) = revision.checked_add(1) else {
        return StopNumbers::RevisionFull;
    };
    match last.checked_add(1) {
        Some(entry) => StopNumbers::Next { revision, entry },
        None => StopNumbers::LogFull,
    }
}

// Rule — The reply stays beside the Agent only for an owner Stop with a conversation that a restart can continue.
#[cfg_attr(verus_keep_ghost, verus_spec(kept => ensures owner_stop_reply_rule(conversation, reason, owner, kept)))]
pub fn keeps_stop_reply(conversation: Option<&str>, reason: &str, owner: &str) -> bool {
    conversation.is_some() && reason == owner
}

// Rule — A lost row supersedes the settlement. Every other failure and a missing entry are errors.
#[cfg_attr(verus_keep_ghost, verus_spec(log =>
    requires forall |error: &E| #[trigger] lost_row.requires((error,)),
        recorded matches Err(error) ==> (forall |yes: bool| !(#[trigger] lost_row.ensures((&error,), yes) && lost_row.ensures((&error,), !yes))),
    ensures owner_stop_log_rule(recorded, lost_row, log),
))]
pub fn stop_log<T, E, F: Fn(&E) -> bool>(
    recorded: Result<Option<T>, E>,
    lost_row: F,
) -> StopLog<E> {
    match recorded {
        Ok(Some(_)) => StopLog::Written,
        Ok(None) => StopLog::Missing,
        Err(error) => {
            if lost_row(&error) {
                StopLog::Superseded
            } else {
                StopLog::Failed(error)
            }
        }
    }
}

// Rule — A Stop fails the Worktree that is still being created and leaves every other one alone.
#[cfg_attr(verus_keep_ghost, verus_spec(fails => ensures stopped_worktree_rule(status, fails)))]
pub fn stop_fails_worktree(status: WorktreeStatus) -> bool {
    matches!(status, WorktreeStatus::Creating)
}

// Rule — The Worktree has failed only after its write was applied.
#[cfg_attr(verus_keep_ghost, verus_spec(failed => ensures stopped_worktree_write_rule(outcome, failed)))]
pub fn worktree_failed(outcome: PreemptionOutcome) -> bool {
    matches!(outcome, PreemptionOutcome::Applied { .. })
}

// Rule — A committed settlement is applied. An unknown one is read back at its own time, and without that time it stays unconfirmed.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures owner_stop_end_rule(completion, end)))]
pub fn stop_end<W, E, P>(completion: Completion<TransitionOutcome, W, E, P>) -> StopEnd<W, E, P> {
    match completion {
        Completion::Unchanged(outcome) => StopEnd::Answer(outcome),
        Completion::Committed(_) => StopEnd::Answer(TransitionOutcome::Applied),
        Completion::Unknown {
            write,
            error,
            operation_time,
        } => match operation_time {
            Some(at) => StopEnd::ReadBack { write, at },
            None => StopEnd::Unconfirmed(error),
        },
    }
}

// Rule — A Stop that cannot be selected names the number that does not fit.
#[cfg_attr(verus_keep_ghost, verus_spec(field => ensures owner_stop_overflow_rule(overflow, field)))]
pub fn stop_overflow_field(overflow: StopWriteOverflow) -> &'static str {
    match overflow {
        StopWriteOverflow::Revision => "owner Stop revision",
        StopWriteOverflow::OriginFence => "originating Stop fence",
    }
}
