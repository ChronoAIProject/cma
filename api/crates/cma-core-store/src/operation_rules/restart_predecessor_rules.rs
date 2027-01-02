//! Retained Stop evidence required by a Restart control snapshot.

use super::control_context_rules::ControlIdentity;
use super::restart_pin_rules::PredecessorStanding;
use cma_operation_runner::fenced_timeout::restart_custody_rules::{
    restart_source_matches, RestartAcceptance, RestartRuntime, RestartSource,
};
use cma_sandbox_domain::{lease::MajorOpKind, status::AgentStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("restart_predecessor_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetainedStop<'a> {
    pub agent: &'a str,
    pub workspace: &'a str,
    pub runtime: RestartRuntime<'a>,
    pub operation: &'a str,
    pub fence: u64,
    pub completed_at: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PredecessorReceipt<'a> {
    pub target: ControlIdentity<'a>,
    pub revision: i64,
    pub owner_stop: bool,
}

// Rule — The optional command receipt must be the same Agent's owner Stop, older than the accepted Restart.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures predecessor_stop_result(agent, agent_revision, restart_revision, receipt, result)))]
pub fn predecessor_stop(
    agent: ControlIdentity<'_>,
    agent_revision: u64,
    restart_revision: i64,
    receipt: Option<PredecessorReceipt<'_>>,
) -> bool {
    let Some(receipt) = receipt else { return true };
    receipt.owner_stop
        && receipt.target.agent == agent.agent
        && receipt.target.owner == agent.owner
        && receipt.target.worktree == agent.worktree
        && receipt.target.workspace == agent.workspace
        && receipt.target.sandbox == agent.sandbox
        && receipt.revision >= 0
        && receipt.revision as u64 <= agent_revision
        && receipt.revision < restart_revision
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PredecessorClose<'a> {
    pub operation: Option<&'a str>,
    pub digest: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ConsumedStop<'a> {
    Numbered {
        stop: RetainedStop<'a>,
        stopped_seconds: Option<u64>,
        completed_seconds: Option<u64>,
    },
    Historical {
        operation: &'a str,
        digest: &'a str,
    },
}

// Rule — Consume the original numbered Stop or the exact historical Close. The two evidence formats cannot substitute for each other.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures consumed_stop_result(agent, generation, receipt_operation, close, source, result)))]
pub fn consumed_stop<'a>(
    agent: ControlIdentity<'_>,
    generation: u64,
    receipt_operation: Option<&'a str>,
    close: PredecessorClose<'_>,
    source: ConsumedStop<'a>,
) -> Option<&'a str> {
    match source {
        ConsumedStop::Numbered {
            stop,
            stopped_seconds,
            completed_seconds,
        } => {
            if close.operation.is_none()
                && close.digest.is_none()
                && stop.agent == agent.agent
                && stop.workspace == agent.workspace
                && stop.runtime.sandbox == agent.sandbox
                && stop.runtime.generation == generation
                && !stop.runtime.home.is_empty()
                && !stop.runtime.boot.is_empty()
                && stop.fence > 0
                && !stop.operation.is_empty()
                && !matches!(receipt_operation, Some(operation) if operation != stop.operation)
                && matches!((stopped_seconds, completed_seconds), (Some(stopped), Some(completed)) if completed <= stopped)
            {
                Some(stop.operation)
            } else {
                None
            }
        }
        ConsumedStop::Historical { operation, digest } => {
            if matches!(close.operation, Some(stored) if stored == operation)
                && matches!(close.digest, Some(stored) if stored == digest)
            {
                receipt_operation
            } else {
                None
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PredecessorRow<'a> {
    pub revision: u64,
    pub conversation: &'a str,
    pub trimmed_conversation: &'a str,
    pub generation: u64,
    pub closed_incarnation: u64,
    pub restart_incarnation: u64,
    pub numbered: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LaterReceipt<'a> {
    pub operation: &'a str,
    pub revision: i64,
}

// Rule — A valid predecessor belongs to the same conversation and precedes both retained controls. At the current revision, numbered evidence needs live Restart custody and historical evidence needs Starting.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures predecessor_position_result(row, agent_revision, agent_conversation, status, consumed, stop, delete, result)))]
pub fn predecessor_position(
    row: PredecessorRow<'_>,
    agent_revision: u64,
    agent_conversation: Option<&str>,
    status: AgentStatus,
    consumed: &str,
    stop: Option<LaterReceipt<'_>>,
    delete: Option<LaterReceipt<'_>>,
) -> PredecessorStanding {
    use PredecessorStanding::*;
    if row.revision > agent_revision
        || !matches!(agent_conversation, Some(conversation) if conversation == row.conversation)
        || row.trimmed_conversation.is_empty()
        || row.generation == 0
        || row.closed_incarnation == 0
        || row.closed_incarnation.checked_add(1) != Some(row.restart_incarnation)
        || matches!(stop, Some(receipt) if receipt.revision as i128 <= row.revision as i128 || receipt.operation == consumed)
        || matches!(delete, Some(receipt) if receipt.revision as i128 <= row.revision as i128 || receipt.operation == consumed)
    {
        Refused
    } else if row.revision < agent_revision {
        Consistent
    } else if row.numbered {
        Present
    } else if matches!(status, AgentStatus::Starting) {
        Consistent
    } else {
        Refused
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ActivePredecessor<'a> {
    pub row: PredecessorRow<'a>,
    pub close: PredecessorClose<'a>,
    pub evidence: Option<RetainedStop<'a>>,
    pub receipt_operation: Option<&'a str>,
    pub stopped_seconds: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AcceptedPredecessor<'a> {
    pub source: RestartAcceptance<'a>,
    pub trimmed_conversation: &'a str,
    pub completed_at: &'a str,
    pub completed_seconds: Option<u64>,
    pub accepted_seconds: Option<u64>,
}

// Rule — A current numbered predecessor binds the live Restart lease and its exact accepted Stop, incarnation and time order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures active_predecessor_result(row, status, kind, current, accepted, result)))]
pub fn active_predecessor(
    row: ActivePredecessor<'_>,
    status: AgentStatus,
    kind: MajorOpKind,
    current: RestartSource<'_>,
    accepted: AcceptedPredecessor<'_>,
) -> bool {
    matches!(status, AgentStatus::Restarting)
        && matches!(kind, MajorOpKind::RestartAgent)
        && restart_source_matches(current, accepted.source)
        && !accepted.trimmed_conversation.is_empty()
        && accepted_predecessor_matches(row, accepted)
}

// Rule — Bind the persisted numbered predecessor to the exact Stop, conversation, incarnation and time order in the acceptance.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures accepted_predecessor_result(row, accepted, result)))]
pub fn accepted_predecessor_matches(
    row: ActivePredecessor<'_>,
    accepted: AcceptedPredecessor<'_>,
) -> bool {
    let Some(stop) = row.evidence else {
        return false;
    };
    let accepted_source = accepted.source;
    let runtime = accepted_source.stopped_runtime;
    row.row.revision == accepted_source.revision
        && row.row.conversation == accepted_source.conversation
        && row.row.generation == runtime.generation
        && row.row.closed_incarnation.checked_add(1) == Some(accepted_source.next_incarnation)
        && row.row.restart_incarnation == accepted_source.next_incarnation
        && row.close.operation.is_none()
        && row.close.digest.is_none()
        && stop.agent == accepted_source.stop_agent
        && stop.workspace == accepted_source.stop_workspace
        && stop.runtime.sandbox == runtime.sandbox
        && stop.runtime.generation == runtime.generation
        && stop.runtime.home == runtime.home
        && stop.runtime.boot == runtime.boot
        && stop.operation == accepted_source.stop_operation
        && stop.fence == accepted_source.stop_fence
        && stop.completed_at == accepted.completed_at
        && accepted_source.stop_agent == accepted_source.agent
        && accepted_source.stop_operation == accepted_source.predecessor
        && !matches!(row.receipt_operation, Some(operation) if operation != accepted_source.predecessor)
        && matches!((row.stopped_seconds, accepted.completed_seconds, accepted.accepted_seconds),
            (Some(stopped), Some(completed), Some(accepted)) if completed <= stopped && stopped <= accepted)
}
