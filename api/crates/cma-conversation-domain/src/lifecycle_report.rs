//! Which event a lifecycle change of a Sandbox must report.

use crate::lifecycle_states::{AgentState, LifecycleOperation, OperationPhase, SandboxState};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_report_spec.rs");

/// The one thing that the event of a lifecycle change describes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LifecycleReport {
    RecoveryQuiesced,
    CredentialChanged,
    Failed,
    StatusChanged,
    Nothing,
}

/// What brought a Sandbox back to active.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivePublication {
    Revived,
    PauseRolledBack,
    Rotated,
}

/// Where the reported earlier status of an Agent comes from.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentStatusSource {
    /// The operation does not report its Agents.
    Unreported,
    /// The status that the Agent's own log row names.
    Logged,
    /// The Agent was paused.
    Paused,
}

// Rule — A change reports one thing. A quiesced recovery comes first, then a new credential, then a failure, then a new status.
#[cfg_attr(verus_keep_ghost, verus_spec(report =>
    ensures lifecycle_report_rule(quiesced, credential, failed, status, report),
))]
pub fn lifecycle_report(
    quiesced: bool,
    credential: bool,
    failed: bool,
    status: bool,
) -> LifecycleReport {
    if quiesced {
        LifecycleReport::RecoveryQuiesced
    } else if credential {
        LifecycleReport::CredentialChanged
    } else if failed {
        LifecycleReport::Failed
    } else if status {
        LifecycleReport::StatusChanged
    } else {
        LifecycleReport::Nothing
    }
}

// Rule — A Sandbox becomes active through its executing Revive or image update, or through the rollback of its Pause.
#[cfg_attr(verus_keep_ghost, verus_spec(publication =>
    ensures publication_event_rule(from, operation, phase, publication),
))]
pub fn active_publication(
    from: SandboxState,
    operation: LifecycleOperation,
    phase: OperationPhase,
) -> Option<ActivePublication> {
    match (from, operation, phase) {
        (SandboxState::Reviving, LifecycleOperation::ReviveSandbox, OperationPhase::Executing) => {
            Some(ActivePublication::Revived)
        }
        (
            SandboxState::Pausing,
            LifecycleOperation::PauseSandbox,
            OperationPhase::FencingRollback,
        ) => Some(ActivePublication::PauseRolledBack),
        (
            SandboxState::Rotating,
            LifecycleOperation::UpdateSandboxImage,
            OperationPhase::Executing,
        ) => Some(ActivePublication::Rotated),
        _ => None,
    }
}

// Rule — A Pause reports each Agent from the status in its log. A Revive and an image update report it from paused. Other operations report none.
#[cfg_attr(verus_keep_ghost, verus_spec(source =>
    ensures agent_origin_rule(operation, source),
))]
pub fn agent_status_source(operation: Option<LifecycleOperation>) -> AgentStatusSource {
    match operation {
        Some(LifecycleOperation::PauseSandbox) => AgentStatusSource::Logged,
        Some(LifecycleOperation::ReviveSandbox | LifecycleOperation::UpdateSandboxImage) => {
            AgentStatusSource::Paused
        }
        _ => AgentStatusSource::Unreported,
    }
}

// Rule — An interrupt reaches a working or waiting Agent that nobody asked to stop, in an active Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(interruptible =>
    ensures interruptible_turn_rule(sandbox, agent, stopping, interruptible),
))]
pub fn turn_is_interruptible(sandbox: SandboxState, agent: AgentState, stopping: bool) -> bool {
    matches!(sandbox, SandboxState::Active)
        && matches!(agent, AgentState::Working | AgentState::WaitingApproval)
        && !stopping
}
