//! Public Agent lifecycle responses for typed Sandbox, Workspace and Agent errors.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_resource_refusal_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LifecycleResourceRefusal<T> {
    Forbidden,
    Conflict(T),
    Invalid(T),
    InvalidDetail(String),
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LifecycleSandboxRefusal<T, U> {
    Resource(LifecycleResourceRefusal<T>),
    Limit { limit: u16, live: u64, usage: U },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LifecycleSandboxFailure<T, U> {
    Forbidden,
    SandboxLimitReached { limit: u16, live: u16, usage: U },
    NameConflict(T),
    SandboxOriginConflict(T),
    NotFound(T),
    ProfileNotFound(T),
    InvalidName(T),
    InvalidOrigin(T),
    TrustConfirmationRequired(T),
    InvalidServiceAccess(T),
    AccountDeletionInProgress,
    CredentialSetupRequired,
    ConnectionsRequired,
    AlwaysOnApprovalRequired,
    GlobalCapacityReached,
    Budget,
    AdmissionPaused,
    InvalidState,
    RetirementCleanupInProgress,
    ServiceAccessRequiresPause,
    Corrupt,
    Unavailable,
}

// Rule — Preserve the original Sandbox refusal family and every payload that its caller exposes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_sandbox_refusal_rule(failure, result)))]
pub fn lifecycle_sandbox_refusal<T, U>(
    failure: LifecycleSandboxFailure<T, U>,
) -> LifecycleSandboxRefusal<T, U> {
    match failure {
        LifecycleSandboxFailure::Forbidden => {
            LifecycleSandboxRefusal::Resource(LifecycleResourceRefusal::Forbidden)
        }
        LifecycleSandboxFailure::NameConflict(input)
        | LifecycleSandboxFailure::SandboxOriginConflict(input)
        | LifecycleSandboxFailure::NotFound(input) => {
            LifecycleSandboxRefusal::Resource(LifecycleResourceRefusal::Conflict(input))
        }
        LifecycleSandboxFailure::ProfileNotFound(input)
        | LifecycleSandboxFailure::InvalidName(input)
        | LifecycleSandboxFailure::InvalidOrigin(input)
        | LifecycleSandboxFailure::TrustConfirmationRequired(input)
        | LifecycleSandboxFailure::InvalidServiceAccess(input) => {
            LifecycleSandboxRefusal::Resource(LifecycleResourceRefusal::Invalid(input))
        }
        LifecycleSandboxFailure::AccountDeletionInProgress
        | LifecycleSandboxFailure::CredentialSetupRequired
        | LifecycleSandboxFailure::ConnectionsRequired
        | LifecycleSandboxFailure::AlwaysOnApprovalRequired
        | LifecycleSandboxFailure::GlobalCapacityReached
        | LifecycleSandboxFailure::Budget
        | LifecycleSandboxFailure::AdmissionPaused
        | LifecycleSandboxFailure::InvalidState
        | LifecycleSandboxFailure::RetirementCleanupInProgress
        | LifecycleSandboxFailure::ServiceAccessRequiresPause
        | LifecycleSandboxFailure::Corrupt
        | LifecycleSandboxFailure::Unavailable => {
            LifecycleSandboxRefusal::Resource(LifecycleResourceRefusal::Unavailable)
        }
        LifecycleSandboxFailure::SandboxLimitReached { limit, live, usage } => {
            LifecycleSandboxRefusal::Limit {
                limit,
                live: live as u64,
                usage,
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LifecycleWorkspaceFailure<T> {
    Forbidden,
    NotFound,
    SandboxNotReady(T),
    NameConflict(T),
    LimitReached(T),
    OriginConflict(T),
    ProfileNotFound(T),
    InvalidProfile(T),
    InvalidOrigin(T),
    Connection,
    RemovalSandboxPaused,
    HasLiveAgents,
    TrustConfirmationRequired,
    RecoveryConflict,
    Budget,
    AdmissionPaused,
    Corrupt,
    Unavailable,
}

// Rule — Preserve the original Workspace refusal family and every payload that its caller exposes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_workspace_refusal_rule(failure, result)))]
pub fn lifecycle_workspace_refusal<T>(
    failure: LifecycleWorkspaceFailure<T>,
) -> LifecycleResourceRefusal<T> {
    match failure {
        LifecycleWorkspaceFailure::Forbidden | LifecycleWorkspaceFailure::NotFound => {
            LifecycleResourceRefusal::Forbidden
        }
        LifecycleWorkspaceFailure::SandboxNotReady(input)
        | LifecycleWorkspaceFailure::NameConflict(input)
        | LifecycleWorkspaceFailure::LimitReached(input)
        | LifecycleWorkspaceFailure::OriginConflict(input) => {
            LifecycleResourceRefusal::Conflict(input)
        }
        LifecycleWorkspaceFailure::ProfileNotFound(input)
        | LifecycleWorkspaceFailure::InvalidProfile(input)
        | LifecycleWorkspaceFailure::InvalidOrigin(input) => {
            LifecycleResourceRefusal::Invalid(input)
        }
        LifecycleWorkspaceFailure::Connection
        | LifecycleWorkspaceFailure::RemovalSandboxPaused
        | LifecycleWorkspaceFailure::HasLiveAgents
        | LifecycleWorkspaceFailure::TrustConfirmationRequired
        | LifecycleWorkspaceFailure::RecoveryConflict
        | LifecycleWorkspaceFailure::Budget
        | LifecycleWorkspaceFailure::AdmissionPaused
        | LifecycleWorkspaceFailure::Corrupt
        | LifecycleWorkspaceFailure::Unavailable => LifecycleResourceRefusal::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LifecycleAgentFailure<T> {
    Forbidden,
    InvalidRequest(String),
    CreationConflict(T),
    StatusConflict(T),
    WorkConflict(T),
    StopReasonConflict(T),
    ControlConflict(T),
    Connection,
    ProfileNotFound,
    WorkspaceNotFound,
    NotFound,
    WorkspaceNotReady,
    SandboxNotReady,
    CapabilityUnsupported,
    RestartRuntimeUnsupported,
    RestartTurnUnsettled,
    LimitReached,
    WorktreeRecoveryConflict,
    LogCapacityExceeded,
    Budget,
    AdmissionPaused,
    ModelFundingUnsupported,
    Corrupt,
    Unavailable,
}

// Rule — Preserve the original Agent refusal family and every payload that its caller exposes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_agent_refusal_rule(failure, result)))]
pub fn lifecycle_agent_refusal<T>(
    failure: LifecycleAgentFailure<T>,
) -> LifecycleResourceRefusal<T> {
    match failure {
        LifecycleAgentFailure::Forbidden => LifecycleResourceRefusal::Forbidden,
        LifecycleAgentFailure::CreationConflict(input)
        | LifecycleAgentFailure::StatusConflict(input)
        | LifecycleAgentFailure::WorkConflict(input)
        | LifecycleAgentFailure::StopReasonConflict(input)
        | LifecycleAgentFailure::ControlConflict(input) => {
            LifecycleResourceRefusal::Conflict(input)
        }
        LifecycleAgentFailure::InvalidRequest(input) => {
            LifecycleResourceRefusal::InvalidDetail(input)
        }
        LifecycleAgentFailure::Connection
        | LifecycleAgentFailure::ProfileNotFound
        | LifecycleAgentFailure::WorkspaceNotFound
        | LifecycleAgentFailure::NotFound
        | LifecycleAgentFailure::WorkspaceNotReady
        | LifecycleAgentFailure::SandboxNotReady
        | LifecycleAgentFailure::CapabilityUnsupported
        | LifecycleAgentFailure::RestartRuntimeUnsupported
        | LifecycleAgentFailure::RestartTurnUnsettled
        | LifecycleAgentFailure::LimitReached
        | LifecycleAgentFailure::WorktreeRecoveryConflict
        | LifecycleAgentFailure::LogCapacityExceeded
        | LifecycleAgentFailure::Budget
        | LifecycleAgentFailure::AdmissionPaused
        | LifecycleAgentFailure::ModelFundingUnsupported
        | LifecycleAgentFailure::Corrupt
        | LifecycleAgentFailure::Unavailable => LifecycleResourceRefusal::Unavailable,
    }
}
