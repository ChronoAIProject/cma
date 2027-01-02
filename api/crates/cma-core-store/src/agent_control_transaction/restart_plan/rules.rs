//! Decide whether a stopped Agent may restart, and what its Restart continues.
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus, WorkspaceStatus};

use crate::{
    agent_control_lineage::rules::stored_text,
    agent_control_transaction::restart_pin::rules::{same_runtime, EffectRuntime},
    agent_restart_predecessor::rules::{same_evidence, times_ordered, StopEvidence},
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The revisions of the parents that a Restart names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ParentRevisions {
    pub worktree: u64,
    pub workspace: u64,
    pub sandbox: u64,
}

/// What a Restart continues, as the caller saw it or as it is stored.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RestartGround<'a> {
    pub conversation: Option<&'a str>,
    pub stop: StopEvidence<'a>,
    pub runtime: Option<EffectRuntime<'a>>,
    pub revisions: ParentRevisions,
}

/// The parents that have to carry a Restart.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RestartParents {
    pub workspace: WorkspaceStatus,
    pub sandbox: SandboxStatus,
    pub credential: bool,
    pub operation: bool,
    pub capture: bool,
}

/// The output that a stored checkpoint keeps, and the place in the log that it follows.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct KeptOutput<'a> {
    pub conversation: &'a str,
    pub incarnation: u64,
    pub after: u64,
}

/// What the first message of the stopped Agent still needs.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirstMessage {
    /// Nothing: there is none, or it has ended.
    Settled,
    /// Its turn is not known to have ended.
    Unsettled,
    /// Its turn has to be proved interrupted by the log at these three places.
    Interrupted {
        started: u64,
        ended: u64,
        stopped: u64,
    },
}

/// The three log entries that prove an interrupted turn. A place that holds another kind is absent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct InterruptedTurn<'a> {
    pub started: Option<u64>,
    pub ended: Option<u64>,
    pub reason: Option<&'a str>,
    pub stopped: &'a str,
    pub ended_at: Option<u64>,
    pub stopped_at: Option<u64>,
}

/// Why Layer 2 did not plan a Restart.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanRefusal {
    TurnUnsettled,
    Conflict,
}

// Rule — A Restart is planned only for a stopped Agent at the revision that the caller saw.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures restart_plan_target_rule(expected, status, seen, revision, admitted)))]
pub fn target_stopped(
    expected: AgentStatus,
    status: AgentStatus,
    seen: u64,
    revision: u64,
) -> bool {
    matches!(expected, AgentStatus::Stopped)
        && matches!(status, AgentStatus::Stopped)
        && revision == seen
}

// Rule — An acknowledged Stop counts only for the named conversation and for the Worktree of the Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(named => ensures restart_plan_acknowledgement_rule(kept, conversation, worktree, named)))]
pub fn acknowledgement_named(kept: (&str, &str), conversation: &str, worktree: &str) -> bool {
    let (kept_conversation, kept_worktree) = kept;
    kept_conversation == conversation && kept_worktree == worktree
}

// Rule — A Restart needs a ready Workspace and an active Sandbox with its credential, without an operation and without a capture.
#[cfg_attr(verus_keep_ghost, verus_spec(ready => ensures restart_plan_parents_rule(parents, ready)))]
pub fn parents_ready(parents: &RestartParents) -> bool {
    matches!(parents.workspace, WorkspaceStatus::Ready)
        && matches!(parents.sandbox, SandboxStatus::Active)
        && parents.credential
        && !parents.operation
        && !parents.capture
}

// Rule — A Restart continues only what is stored now: the same runtime, the same revisions, the same conversation and the same Stop.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures restart_plan_ground_rule(stored, named, same)))]
pub fn same_ground(stored: &RestartGround<'_>, named: &RestartGround<'_>) -> bool {
    let runtime = match (stored.runtime, named.runtime) {
        (Some(stored), Some(named)) => same_runtime(&stored, &named),
        (None, None) => true,
        _ => false,
    };
    let conversation = match (stored.conversation, named.conversation) {
        (Some(stored), Some(named)) => stored == named,
        _ => false,
    };
    runtime
        && conversation
        && stored.revisions.worktree == named.revisions.worktree
        && stored.revisions.workspace == named.revisions.workspace
        && stored.revisions.sandbox == named.revisions.sandbox
        && same_evidence(&stored.stop, &named.stop)
}

// Rule — A Restart is admitted only on ready parents and only when its source is what is stored now. Both are needed.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures restart_plan_source_rule(parents, stored, named, admitted)))]
pub fn source_admitted(
    parents: &RestartParents,
    stored: &RestartGround<'_>,
    named: &RestartGround<'_>,
) -> bool {
    parents_ready(parents) && same_ground(stored, named)
}

// Rule — A kept output belongs to a Restart only in the same conversation and incarnation, and not beyond the end of the log.
#[cfg_attr(verus_keep_ghost, verus_spec(retained => ensures restart_plan_output_rule(kept, conversation, incarnation, last, retained)))]
pub fn output_retained(
    kept: &KeptOutput<'_>,
    conversation: Option<&str>,
    incarnation: Option<u64>,
    last: u64,
) -> bool {
    incarnation == Some(kept.incarnation)
        && stored_text(conversation, kept.conversation)
        && kept.after <= last
}

// Rule — An open first message needs a known turn that is no longer active and that ended just before the last entry.
#[cfg_attr(verus_keep_ghost, verus_spec(message => ensures restart_plan_message_rule(open, turn, active, last, message)))]
pub fn first_message(open: bool, turn: Option<u64>, active: bool, last: u64) -> FirstMessage {
    if !open {
        return FirstMessage::Settled;
    }
    match turn {
        Some(started) if !active && last > 0 && last - 1 > started => FirstMessage::Interrupted {
            started,
            ended: last - 1,
            stopped: last,
        },
        _ => FirstMessage::Unsettled,
    }
}

// Rule — A turn was interrupted only when the log holds its start, its interruption and then the Stop of the owner that the Agent records.
#[cfg_attr(verus_keep_ghost, verus_spec(proved => ensures restart_plan_interruption_rule(turn, log, stopped_at, proved)))]
pub fn interruption_proved(turn: u64, log: &InterruptedTurn<'_>, stopped_at: Option<&str>) -> bool {
    log.started == Some(turn)
        && log.ended == Some(turn)
        && stored_text(log.reason, "owner")
        && stored_text(stopped_at, log.stopped)
        && times_ordered(log.ended_at, log.stopped_at)
}

// Rule — A Restart opens the incarnation after the present one.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures restart_plan_incarnation_rule(present, next)))]
pub fn next_incarnation(present: Option<u64>) -> Option<u64> {
    match present {
        Some(present) => present.checked_add(1),
        None => None,
    }
}

// Rule — A refused plan names the unsettled turn when one was interrupted or is still active, and is a conflict without one.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures restart_plan_refusal_rule(interrupted, active, refusal)))]
pub fn plan_refusal(interrupted: bool, active: bool) -> PlanRefusal {
    if interrupted || active {
        PlanRefusal::TurnUnsettled
    } else {
        PlanRefusal::Conflict
    }
}

// Rule — Each event of a Restart takes the next place in the log, and none goes beyond the planned end.
#[cfg_attr(verus_keep_ghost, verus_spec(place => ensures restart_plan_place_rule(last, planned, index, place)))]
pub fn entry_place(last: u64, planned: u64, index: u64) -> Option<u64> {
    if last < planned && index < planned - last {
        Some(last + index + 1)
    } else {
        None
    }
}
