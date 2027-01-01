//! Decide which publication may continue as the first adoption of its Agent.
use crate::{
    agent_capacity_recovery::observations::rules::ReportedDisposition,
    agent_worker_transaction::adoption_witness::rules::{
        startup_step, step_pending, ReplacementFence, StepFacts,
    },
};
use cma_sandbox_domain::{lease::MajorOpKind, status::AgentStatus, OpExecPhase};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What the log entries of one publication report.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublishedEvents {
    Nothing,
    /// The conversation was opened, and then the status changed from the first to the second.
    Opened(AgentStatus, AgentStatus),
    Other,
}

/// One log entry of a publication, as far as an opening asks for it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventName {
    ConversationOpened,
    /// The status before the change, and the status after it.
    StatusChanged(AgentStatus, AgentStatus),
    Other,
}

/// The operation lease of the stored Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct WorkerLease<'a> {
    pub kind: MajorOpKind,
    pub phase: OpExecPhase,
    pub owner: &'a str,
    pub fence: u64,
    pub until_ms: i64,
    pub deadline_ms: i64,
}

/// The worker that publishes, and the fence it was given.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct Publisher<'a> {
    pub holder: &'a str,
    pub fence: u64,
}

/// The stored Agent beside the Agent that is published. Pairs hold the stored value first.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct Change<'a> {
    pub status: (AgentStatus, AgentStatus),
    pub conversation: (Option<&'a str>, Option<&'a str>),
    pub generation: (Option<u64>, Option<u64>),
    pub last_seq: (u64, u64),
    pub same_receipts: bool,
    pub next_leased: bool,
    pub events: PublishedEvents,
    pub worktree_changed: bool,
    pub sandbox_event: bool,
}

/// Whether a new writer may take over, or the lineage that decides it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Replacement<L> {
    Answer(bool),
    Compare(L),
}

// Rule — Two optional names agree when both are absent or both are the same text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_adoption_name_rule(stored, given, result)))]
pub fn same_name(stored: Option<&str>, given: Option<&str>) -> bool {
    match (stored, given) {
        (Some(stored), Some(given)) => stored == given,
        (None, None) => true,
        _ => false,
    }
}

// Rule — A worker holds the lease under its own name and fence, before both the lease and its deadline end.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adoption_lease_rule(lease, publisher, now, result)))]
pub fn lease_held(
    lease: Option<WorkerLease<'_>>,
    publisher: &Publisher<'_>,
    now: Option<u64>,
) -> bool {
    let (Some(lease), Some(seconds)) = (lease, now) else {
        return false;
    };
    // The last second whose milliseconds are a stored number.
    if seconds > 9_223_372_036_854_775 {
        return false;
    }
    let now_ms = (seconds * 1_000) as i64;
    lease.owner == publisher.holder
        && lease.fence == publisher.fence
        && now_ms < lease.until_ms
        && now_ms < lease.deadline_ms
}

// Rule — A Restart completes its connection when its own worker makes the Agent ready in the same conversation and changes nothing else.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adoption_connection_rule(lease, publisher, change, result)))]
pub fn connection_completes(
    lease: Option<WorkerLease<'_>>,
    publisher: &Publisher<'_>,
    change: &Change<'_>,
) -> bool {
    let Some(lease) = lease else {
        return false;
    };
    matches!(change.status, (AgentStatus::Restarting, AgentStatus::Ready))
        && matches!(lease.kind, MajorOpKind::RestartAgent)
        && matches!(lease.phase, OpExecPhase::Executing)
        && lease.fence == publisher.fence
        && lease.owner == publisher.holder
        && !change.next_leased
        && change.conversation.0.is_some()
        && same_name(change.conversation.0, change.conversation.1)
        && matches!(change.events, PublishedEvents::Nothing)
        && change.last_seq.0 == change.last_seq.1
        && !change.worktree_changed
        && !change.sandbox_event
}

// Rule — A publication is adopted when it opens a starting Agent as ready, or completes the connection of a Restart.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adoption_publication_rule(lease, publisher, change, result)))]
pub fn adoptable(
    lease: Option<WorkerLease<'_>>,
    publisher: &Publisher<'_>,
    change: &Change<'_>,
) -> bool {
    matches!(
        change.events,
        PublishedEvents::Opened(AgentStatus::Starting, AgentStatus::Ready)
    ) || connection_completes(lease, publisher, change)
}

// Rule — A worker continues only the pending step that it has read: at the same revision, under its live lease, in the same conversation with the same receipts, and with the events of that step.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adoption_source_rule(step, revision, lease, publisher, now, change, result)))]
pub fn source_continues(
    step: &StepFacts<'_>,
    revision: (u64, u64),
    lease: Option<WorkerLease<'_>>,
    publisher: &Publisher<'_>,
    now: Option<u64>,
    change: &Change<'_>,
) -> bool {
    let same_generation = match change.generation {
        (Some(stored), Some(given)) => stored == given,
        (None, None) => true,
        _ => false,
    };
    let opened = startup_step(step) && matches!(change.events, PublishedEvents::Opened(_, _));
    step_pending(step)
        && revision.0 == revision.1
        && lease_held(lease, publisher, now)
        && same_name(change.conversation.0, change.conversation.1)
        && same_generation
        && change.same_receipts
        && (opened || connection_completes(lease, publisher, change))
}

// Rule — A startup is judged with the Worktree that it publishes, everything else with the stored one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adoption_worktree_rule(startup, stored, published, result)))]
pub fn judged_worktree<W>(startup: bool, stored: W, published: Option<W>) -> W {
    match published {
        Some(published) if startup => published,
        _ => stored,
    }
}

// Rule — Only a source that continues its original work is adopted.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adoption_disposition_rule(disposition, result)))]
pub fn original_work_continues(disposition: ReportedDisposition) -> bool {
    matches!(disposition, ReportedDisposition::ContinueOriginalWork)
}

// Rule — A row without a witness and a published witness allow a new writer; a refused or unreadable one does not; a retired one is decided by its lineage.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adoption_replacement_rule(witness, result)))]
pub fn replacement_answer<L>(witness: Option<(ReplacementFence, L)>) -> Replacement<L> {
    match witness {
        None => Replacement::Answer(true),
        Some((fence, lineage)) => match fence {
            ReplacementFence::Allow => Replacement::Answer(true),
            ReplacementFence::Refuse | ReplacementFence::Unreadable => Replacement::Answer(false),
            ReplacementFence::CheckLineage => Replacement::Compare(lineage),
        },
    }
}

// Rule — A lineage is compared only when both rows are stored.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adoption_rows_rule(workspace, worktree, result)))]
pub fn stored_rows<A, B>(workspace: Option<A>, worktree: Option<B>) -> Option<(A, B)> {
    match (workspace, worktree) {
        (Some(workspace), Some(worktree)) => Some((workspace, worktree)),
        _ => None,
    }
}

// Rule — An opening is exactly two entries in this order: the opened conversation and the change of the status. No entry reports nothing, and every other list is something else.
#[cfg_attr(verus_keep_ghost, verus_spec(events => ensures adoption_events_rule(names@, events)))]
pub fn published_events(names: &[EventName]) -> PublishedEvents {
    if names.len() == 0 {
        return PublishedEvents::Nothing;
    }
    if names.len() != 2 {
        return PublishedEvents::Other;
    }
    match (names[0], names[1]) {
        (EventName::ConversationOpened, EventName::StatusChanged(from, to)) => {
            PublishedEvents::Opened(from, to)
        }
        _ => PublishedEvents::Other,
    }
}
