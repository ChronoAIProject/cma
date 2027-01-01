//! Decide what the removal of a Workspace may do with one child Agent.
use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind},
    status::{AgentStatus, SandboxStatus, WorkspaceStatus},
    OpExecPhase,
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

use crate::{agent_control_receipt::rules::ControlKind, agent_worker_capacity::rules::same_status};

/// The child that the removal expects and the child that is stored.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ChildPosition {
    pub expected: (AgentStatus, u64),
    pub current: (AgentStatus, u64),
    pub workspace: WorkspaceStatus,
}

/// What the removal does next with its child.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChildStep {
    /// The control is running; report it.
    Pending,
    /// The Sandbox is paused; settle the running Delete here.
    Settle,
    /// The Delete is over; report it when its history is settled.
    Settled,
    /// Admit a new control.
    Admit,
    /// Admit a Delete over the running Stop.
    Supersede,
    Refuse,
}

/// The kind of a storage failure while an offline Delete is settled.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageFailure {
    Conflict,
    SandboxNotReady,
    Unavailable,
    Other,
}

/// How the control reports a storage failure.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureRoute {
    Storage,
    Conflict,
    Unavailable,
}

// Rule — An operation counts only with an ID, a holder and an original fence that is not newer than its present one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures child_custody_rule(lease, result)))]
pub fn custody_named(lease: &LeaseObservation<'_>) -> bool {
    !lease.id.is_empty()
        && !lease.owner.is_empty()
        && lease.origin > 0
        && lease.origin <= lease.fence
}

// Rule — A child control needs the exact expected child, a Workspace that is being removed, and that running removal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_child_rule(child, removal, result)))]
pub fn child_admitted(child: &ChildPosition, removal: &LeaseObservation<'_>) -> bool {
    child.current.1 == child.expected.1
        && same_status(child.current.0, child.expected.0)
        && matches!(child.workspace, WorkspaceStatus::Removing)
        && matches!(removal.kind, MajorOpKind::RemoveWorkspace)
        && matches!(removal.phase, OpExecPhase::Executing)
        && custody_named(removal)
}

// Rule — The stored operation must be present and equal to the given one.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forall |stored: &L| #[trigger] same.requires((stored, given)),
        forall |stored: &L, yes: bool| !(#[trigger] same.ensures((stored, given), yes) && same.ensures((stored, given), !yes)),
    ensures stored_operation_rule(stored, given, same, result),
))]
pub fn operation_current<L, F: FnOnce(&L, &L) -> bool>(
    stored: Option<&L>,
    given: &L,
    same: F,
) -> bool {
    match stored {
        Some(stored) => same(stored, given),
        None => false,
    }
}

// Rule — A removal stops an Agent only for its owner, and may always delete it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures child_action_rule(kind, stop_reason, result)))]
pub fn child_action(kind: ControlKind, stop_reason: Option<&str>) -> Option<ControlKind> {
    match (kind, stop_reason) {
        (ControlKind::Delete, _) => Some(ControlKind::Delete),
        (ControlKind::Stop, Some(reason)) if reason == "owner" => Some(ControlKind::Stop),
        (ControlKind::Stop, _) => None,
    }
}

// Rule — An active Sandbox runs each control once: Stop on a live Agent, Delete on a stopped or failed one. A paused Sandbox only deletes, and settles the running Delete itself.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures child_step_rule(sandbox, agent, action, result)))]
pub fn child_step(
    sandbox: SandboxStatus,
    agent: AgentStatus,
    action: Option<ControlKind>,
) -> ChildStep {
    match (sandbox, action) {
        (SandboxStatus::Active, Some(ControlKind::Stop)) => match agent {
            AgentStatus::Stopping | AgentStatus::Deleting => ChildStep::Pending,
            _ if agent.is_live() => ChildStep::Admit,
            _ => ChildStep::Refuse,
        },
        (SandboxStatus::Active, Some(ControlKind::Delete)) => match agent {
            AgentStatus::Stopping | AgentStatus::Deleting => ChildStep::Pending,
            AgentStatus::Stopped | AgentStatus::Failed => ChildStep::Admit,
            AgentStatus::Deleted => ChildStep::Settled,
            _ => ChildStep::Refuse,
        },
        (SandboxStatus::Paused, Some(ControlKind::Delete)) => match agent {
            AgentStatus::Deleting => ChildStep::Settle,
            AgentStatus::Deleted => ChildStep::Settled,
            AgentStatus::Stopping => ChildStep::Supersede,
            _ => ChildStep::Admit,
        },
        _ => ChildStep::Refuse,
    }
}

// Rule — A running Stop has a requested reason and a running Delete has none; no other state is pending.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_control_rule(status, requested, result)))]
pub fn pending_control(status: AgentStatus, requested: Option<&str>) -> Option<ControlKind> {
    match (status, requested) {
        (AgentStatus::Stopping, Some(_)) => Some(ControlKind::Stop),
        (AgentStatus::Deleting, None) => Some(ControlKind::Delete),
        _ => None,
    }
}

// Rule — The running control must be of the pending kind, executing and named.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_custody_rule(lease, kind, result)))]
pub fn pending_custody(lease: &LeaseObservation<'_>, kind: ControlKind) -> bool {
    let same = match kind {
        ControlKind::Stop => matches!(lease.kind, MajorOpKind::StopAgent),
        ControlKind::Delete => matches!(lease.kind, MajorOpKind::DeleteAgent),
    };
    same && matches!(lease.phase, OpExecPhase::Executing) && custody_named(lease)
}

// Rule — A pending control is held only when the stored operation runs it and the Agent carries exactly this operation. The Agent is compared last.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forall |held: &L| #[trigger] same.requires((held, stored)),
        forall |held: &L, yes: bool| !(#[trigger] same.ensures((held, stored), yes) && same.ensures((held, stored), !yes)),
    ensures child_pending_rule(lease, kind, held, stored, same, result),
))]
pub fn pending_held<L, F: FnOnce(&L, &L) -> bool>(
    lease: &LeaseObservation<'_>,
    kind: ControlKind,
    held: Option<&L>,
    stored: &L,
    same: F,
) -> bool {
    pending_custody(lease, kind) && operation_current(held, stored, same)
}

// Rule — A Workspace removal settles a Delete offline only without a runtime and with an attached home.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures offline_delete_rule(workspace_control, runtime, home, result)))]
pub fn offline_delete_allowed<R, H>(
    workspace_control: bool,
    runtime: Option<&R>,
    home: Option<&H>,
) -> bool {
    !workspace_control || (runtime.is_none() && home.is_some())
}

// Rule — A Workspace removal reports a conflict or an unavailable store by name; every other failure keeps the storage mapping.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures offline_failure_rule(failure, workspace_control, result)))]
pub fn offline_failure(failure: StorageFailure, workspace_control: bool) -> FailureRoute {
    if !workspace_control {
        return FailureRoute::Storage;
    }
    match failure {
        StorageFailure::Conflict | StorageFailure::SandboxNotReady => FailureRoute::Conflict,
        StorageFailure::Unavailable => FailureRoute::Unavailable,
        StorageFailure::Other => FailureRoute::Storage,
    }
}

// Rule — Each child control has its own effect name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures child_effect_rule(kind, result)))]
pub fn child_effect(kind: ControlKind) -> &'static str {
    match kind {
        ControlKind::Stop => "workspace_child_stop",
        ControlKind::Delete => "workspace_child_delete",
    }
}
