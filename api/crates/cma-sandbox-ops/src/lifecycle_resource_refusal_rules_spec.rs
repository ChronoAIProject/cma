verus! {

pub open spec fn lifecycle_sandbox_refusal_rule<T, U>(
    failure: LifecycleSandboxFailure<T, U>, result: LifecycleSandboxRefusal<T, U>,
) -> bool {
    match result {
        LifecycleSandboxRefusal::Resource(LifecycleResourceRefusal::Forbidden) => failure is Forbidden,
        LifecycleSandboxRefusal::Resource(LifecycleResourceRefusal::Conflict(actual)) => match failure {
            LifecycleSandboxFailure::NameConflict(input) | LifecycleSandboxFailure::SandboxOriginConflict(input) | LifecycleSandboxFailure::NotFound(input) => actual == input,
            _ => false,
        },
        LifecycleSandboxRefusal::Resource(LifecycleResourceRefusal::Invalid(actual)) => match failure {
            LifecycleSandboxFailure::ProfileNotFound(input) | LifecycleSandboxFailure::InvalidName(input) | LifecycleSandboxFailure::InvalidOrigin(input) | LifecycleSandboxFailure::TrustConfirmationRequired(input) | LifecycleSandboxFailure::InvalidServiceAccess(input) => actual == input,
            _ => false,
        },
        LifecycleSandboxRefusal::Resource(LifecycleResourceRefusal::InvalidDetail(actual)) => false,
        LifecycleSandboxRefusal::Resource(LifecycleResourceRefusal::Unavailable) => failure is AccountDeletionInProgress || failure is CredentialSetupRequired || failure is ConnectionsRequired || failure is AlwaysOnApprovalRequired || failure is GlobalCapacityReached || failure is Budget || failure is AdmissionPaused || failure is InvalidState || failure is RetirementCleanupInProgress || failure is ServiceAccessRequiresPause || failure is Corrupt || failure is Unavailable,
        LifecycleSandboxRefusal::Limit { limit, live, usage } => match failure {
            LifecycleSandboxFailure::SandboxLimitReached { limit: expected_limit, live: expected_live, usage: expected } =>
                limit == expected_limit && live as int == expected_live as int && usage == expected,
            _ => false,
        },
    }
}

pub open spec fn lifecycle_workspace_refusal_rule<T>(
    failure: LifecycleWorkspaceFailure<T>, result: LifecycleResourceRefusal<T>,
) -> bool {
    match result {
        LifecycleResourceRefusal::Forbidden => failure is Forbidden || failure is NotFound,
        LifecycleResourceRefusal::Conflict(actual) => match failure {
            LifecycleWorkspaceFailure::SandboxNotReady(input) | LifecycleWorkspaceFailure::NameConflict(input) | LifecycleWorkspaceFailure::LimitReached(input) | LifecycleWorkspaceFailure::OriginConflict(input) => actual == input,
            _ => false,
        },
        LifecycleResourceRefusal::Invalid(actual) => match failure {
            LifecycleWorkspaceFailure::ProfileNotFound(input) | LifecycleWorkspaceFailure::InvalidProfile(input) | LifecycleWorkspaceFailure::InvalidOrigin(input) => actual == input,
            _ => false,
        },
        LifecycleResourceRefusal::InvalidDetail(actual) => false,
        LifecycleResourceRefusal::Unavailable => failure is Connection || failure is RemovalSandboxPaused || failure is HasLiveAgents || failure is TrustConfirmationRequired || failure is RecoveryConflict || failure is Budget || failure is AdmissionPaused || failure is Corrupt || failure is Unavailable,
    }
}

pub open spec fn lifecycle_agent_refusal_rule<T>(
    failure: LifecycleAgentFailure<T>, result: LifecycleResourceRefusal<T>,
) -> bool {
    match result {
        LifecycleResourceRefusal::Forbidden => failure is Forbidden,
        LifecycleResourceRefusal::Conflict(actual) => match failure {
            LifecycleAgentFailure::CreationConflict(input) | LifecycleAgentFailure::StatusConflict(input) | LifecycleAgentFailure::WorkConflict(input) | LifecycleAgentFailure::StopReasonConflict(input) | LifecycleAgentFailure::ControlConflict(input) => actual == input,
            _ => false,
        },
        LifecycleResourceRefusal::Invalid(actual) => false,
        LifecycleResourceRefusal::InvalidDetail(actual) => match failure {
            LifecycleAgentFailure::InvalidRequest(input) => actual == input,
            _ => false,
        },
        LifecycleResourceRefusal::Unavailable => failure is Connection || failure is ProfileNotFound || failure is WorkspaceNotFound || failure is NotFound || failure is WorkspaceNotReady || failure is SandboxNotReady || failure is CapabilityUnsupported || failure is RestartRuntimeUnsupported || failure is RestartTurnUnsettled || failure is LimitReached || failure is WorktreeRecoveryConflict || failure is LogCapacityExceeded || failure is Budget || failure is AdmissionPaused || failure is ModelFundingUnsupported || failure is Corrupt || failure is Unavailable,
    }
}

}
