use super::status::{AgentStatus, SandboxStatus, WorkspaceStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("admission_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdmissionState<'a> {
    pub sandbox: SandboxStatus,
    /// The pinned rotation target or the pending follow-up from a same-image revive.
    pub in_flight_update_target: Option<&'a str>,
    pub has_working_agent: bool,
}

impl AdmissionState<'_> {
    // formal: no decision — Carry the supplied Sandbox status and initialize the two absent facts.
    pub const fn new(sandbox: SandboxStatus) -> Self {
        Self {
            sandbox,
            in_flight_update_target: None,
            has_working_agent: false,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdmissionRequest<'a> {
    Turn(AgentStatus),
    Pause,
    Revive,
    Update { target_image: &'a str },
    StopAgent(AgentStatus),
    RestartAgent(AgentStatus),
    DeleteAgent(AgentStatus),
    RemoveWorkspace(WorkspaceStatus),
    Retire,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdmissionDecision {
    /// Proceed with the state-specific path, including queueing and offline removal.
    Admit,
    /// Return the existing result or reuse the admitted operation in progress.
    Idempotent,
    Conflict409,
    Gone410,
    /// Fence the superseded work in the same transaction that admits the request.
    Preempt,
}

/// Classify a new request using a snapshot from its admission transaction.
/// Request receipts govern exact replays independently of the current state.
/// Rule — Classify the request from the supplied snapshot with retirement and child refusal precedence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_result(state, request, result)))]
pub fn classify_request(
    state: AdmissionState<'_>,
    request: AdmissionRequest<'_>,
) -> AdmissionDecision {
    use AdmissionDecision::{Admit, Conflict409, Gone410, Idempotent, Preempt};
    use AdmissionRequest::*;
    use SandboxStatus::*;

    let sandbox = state.sandbox;
    if matches!(sandbox, Retired | Retiring) {
        // Retirement seals descendants in the same transaction as the sandbox.
        return match request {
            Retire | DeleteAgent(_) | RemoveWorkspace(_) => Idempotent,
            Turn(_) | Pause | Revive | Update { .. } | StopAgent(_) | RestartAgent(_) => Gone410,
        };
    }

    let destructive_decision = match sandbox {
        Provisioning | Pausing | Reviving | Rotating => Preempt,
        _ => Admit,
    };
    match request {
        Retire => destructive_decision,
        DeleteAgent(agent) => match agent {
            AgentStatus::Deleting | AgentStatus::Deleted => Idempotent,
            AgentStatus::Starting | AgentStatus::Restarting => Preempt,
            // Delete takes over an unfinished Stop only where the offline parent
            // proves the Stop final. Elsewhere the Stop settles first.
            AgentStatus::Stopping if matches!(sandbox, Paused) => Preempt,
            AgentStatus::Stopping => Conflict409,
            // Stop settles unfinished commands before a running agent can be purged.
            AgentStatus::Ready | AgentStatus::Working | AgentStatus::WaitingApproval => {
                if matches!(sandbox, Active) {
                    Conflict409
                } else {
                    destructive_decision
                }
            }
            _ => destructive_decision,
        },
        RemoveWorkspace(workspace) => match workspace {
            WorkspaceStatus::Removing | WorkspaceStatus::Removed => Idempotent,
            WorkspaceStatus::Preparing => Preempt,
            WorkspaceStatus::Ready | WorkspaceStatus::Failed => destructive_decision,
        },
        Pause => match sandbox {
            Active => Admit,
            Pausing | Paused => Idempotent,
            _ => Conflict409,
        },
        Revive => match sandbox {
            Paused => Admit,
            Active | Reviving | Rotating => Idempotent,
            _ => Conflict409,
        },
        Update { target_image } => match sandbox {
            Active if state.in_flight_update_target.is_none() && !state.has_working_agent => Admit,
            // Store the target and admit same-image revive before starting the update.
            Paused => Admit,
            Active | Reviving | Rotating => {
                if matches!(state.in_flight_update_target, Some(pinned) if pinned == target_image) {
                    Idempotent
                } else {
                    Conflict409
                }
            }
            _ => Conflict409,
        },
        Turn(agent) => match agent {
            AgentStatus::Deleting | AgentStatus::Deleted => Gone410,
            AgentStatus::Starting
            | AgentStatus::Ready
            | AgentStatus::Working
            | AgentStatus::WaitingApproval
            | AgentStatus::Paused => {
                if matches!(sandbox, Failed) {
                    Conflict409
                } else {
                    // The caller persists the turn while startup, pause, or recovery settles.
                    Admit
                }
            }
            _ => Conflict409,
        },
        StopAgent(agent) => match (sandbox, agent) {
            (_, AgentStatus::Deleting | AgentStatus::Deleted) => Gone410,
            (Active | Provisioning | Reviving, AgentStatus::Starting) => Preempt,
            (Active, AgentStatus::Working | AgentStatus::WaitingApproval | AgentStatus::Ready) => {
                Admit
            }
            (Active, AgentStatus::Stopping | AgentStatus::Stopped) => Idempotent,
            _ => Conflict409,
        },
        RestartAgent(agent) => match (sandbox, agent) {
            (_, AgentStatus::Deleting | AgentStatus::Deleted) => Gone410,
            (Active, AgentStatus::Stopped) => Admit,
            _ => Conflict409,
        },
    }
}
