//! Which Agent ends together with the failed lifecycle Create of its Sandbox.
use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind},
    status::{AgentStatus, SandboxStatus, WorktreeStatus},
    OpExecPhase,
};

use crate::create_rollback::rules::STARTUP_UNCLAIMED;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The owner, the Sandbox and the Workspace of one row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Place<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub workspace: &'a str,
}

/// Two rows stand below the same Workspace of the same owner.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same == (place_view(left) == place_view(right))))]
fn same_place(left: Place<'_>, right: Place<'_>) -> bool {
    left.owner == right.owner && left.sandbox == right.sandbox && left.workspace == right.workspace
}

/// A row and the lifecycle operation that created it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Created<'a> {
    pub place: Place<'a>,
    /// Only a lifecycle Create names its operation.
    pub operation: Option<&'a str>,
}

/// The Create of the parent also created this Agent. Two unnamed operations are never the same.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same == created_together(parent, agent)))]
fn same_create(parent: Created<'_>, agent: Created<'_>) -> bool {
    match (parent.operation, agent.operation) {
        (Some(parent_operation), Some(agent_operation)) => {
            parent_operation == agent_operation && same_place(parent.place, agent.place)
        }
        _ => false,
    }
}

/// The row of an Agent whose parent failed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AgentRow {
    pub status: AgentStatus,
    /// Neither the Agent nor its row shows that a runtime was opened.
    pub never_opened: bool,
    /// The row names a receiver.
    pub receiver: bool,
    /// The row names a runtime attachment.
    pub runtime: bool,
    pub stop_requested: bool,
    pub work_leased: bool,
    /// An operation holds the Agent.
    pub operating: bool,
    /// The first message still waits for its end.
    pub message_open: bool,
}

/// What a failed Create does with the Agent that it created.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BootstrapStep {
    Refuse,
    /// The Agent has ended already.
    Settled,
    Fail,
}

/// A failed Create ends only its own Agent. A runtime, a receiver or other work on that Agent
/// stops it.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures bootstrap_step_rule(parent, agent, row, step)))]
pub fn bootstrap_step(parent: Created<'_>, agent: Created<'_>, row: AgentRow) -> BootstrapStep {
    if !same_create(parent, agent)
        || !row.never_opened
        || row.receiver
        || row.runtime
        || row.stop_requested
        || row.work_leased
    {
        return BootstrapStep::Refuse;
    }
    match row.status {
        AgentStatus::Starting => {
            if row.operating {
                BootstrapStep::Fail
            } else {
                BootstrapStep::Refuse
            }
        }
        AgentStatus::Stopped | AgentStatus::Deleted | AgentStatus::Failed => {
            if row.operating || row.message_open {
                BootstrapStep::Refuse
            } else {
                BootstrapStep::Settled
            }
        }
        _ => BootstrapStep::Refuse,
    }
}

/// The Sandbox whose Create failed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct FailedParent<'a> {
    pub created: Created<'a>,
    pub status: SandboxStatus,
}

/// The Agent that waits for its first claim.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WaitingAgent<'a> {
    pub id: &'a str,
    pub worktree: &'a str,
    pub created: Created<'a>,
    pub status: AgentStatus,
    pub stop_requested: bool,
    pub work_leased: bool,
    pub runtime_unused: bool,
}

/// The Worktree that was created for the Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct EmptyTree<'a> {
    pub id: &'a str,
    pub agent: Option<&'a str>,
    pub place: Place<'a>,
    pub status: WorktreeStatus,
    /// The Worktree holds no commit yet.
    pub empty: bool,
}

/// The startup of the parent's own Create, before any member claimed it.
#[cfg_attr(verus_keep_ghost, verus_spec(unclaimed => ensures unclaimed == unclaimed_start(lease, operation)))]
fn unclaimed_startup(lease: &LeaseObservation<'_>, operation: Option<&str>) -> bool {
    let named = match operation {
        Some(operation) => lease.id == operation,
        None => false,
    };
    named
        && matches!(lease.kind, MajorOpKind::StartAgent)
        && matches!(lease.phase, OpExecPhase::Executing)
        && lease.owner == STARTUP_UNCLAIMED
        && lease.fence == 1
}

/// A failed Create ends only its own Agent, before a member claimed it and before its Worktree
/// holds a commit.
#[cfg_attr(verus_keep_ghost, verus_spec(ends => ensures bootstrap_end_rule(parent, agent, lease, tree, ends)))]
pub fn ends_with_parent(
    parent: FailedParent<'_>,
    agent: WaitingAgent<'_>,
    lease: Option<&LeaseObservation<'_>>,
    tree: EmptyTree<'_>,
) -> bool {
    let waiting = matches!(agent.status, AgentStatus::Starting)
        && !agent.stop_requested
        && !agent.work_leased
        && agent.runtime_unused;
    let unclaimed = match lease {
        Some(lease) => unclaimed_startup(lease, parent.created.operation),
        None => false,
    };
    let own_tree = match tree.agent {
        Some(holder) => holder == agent.id,
        None => false,
    };
    matches!(parent.status, SandboxStatus::Failed)
        && same_create(parent.created, agent.created)
        && waiting
        && unclaimed
        && own_tree
        && tree.id == agent.worktree
        && matches!(tree.status, WorktreeStatus::Creating)
        && tree.empty
        && same_place(tree.place, agent.created.place)
}

/// An open first message has exactly one durable command, and that command still waits.
#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures bootstrap_command_rule(recorded, pending, message, fits)))]
pub fn command_fits(recorded: bool, pending: bool, message: bool) -> bool {
    recorded == pending && pending == message
}
