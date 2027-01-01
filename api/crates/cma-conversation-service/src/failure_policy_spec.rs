use cma_conversation_domain::command_preparation_error::CommandPreparationError;
use cma_conversation_domain::command_readiness::CommandReadiness;
use cma_sandbox_domain::command_failure_code::command_from_budget_rule;

verus! {

pub open spec fn operation_failure_rule<B>(observed: &OperationFailure<B>, result: &AttemptFailure<B>) -> bool {
    let live_status_conflict = match observed { OperationFailure::StatusConflict { live } => *live, _ => false };
    let stopped_status_conflict = match observed { OperationFailure::StatusConflict { live } => !*live, _ => false };
    &&& (result is Retry) == (observed is Temporary || live_status_conflict)
    &&& (result is RetryAttachment) == (observed is AttachmentUnavailable)
    &&& match result {
        AttemptFailure::Reject(reason) => match reason {
            CommandRefusal::Budget(actual) => match observed { OperationFailure::Budget(expected) => *actual == *expected, _ => false },
            CommandRefusal::SessionCapacity => observed is CapacityUnavailable,
            CommandRefusal::CredentialSetup => observed is CredentialSetupRequired,
            CommandRefusal::Connections => observed is ConnectionsRequired,
            CommandRefusal::AuthorityRevoked => observed is Forbidden,
            CommandRefusal::AgentUnavailable => observed is MissingAgent || stopped_status_conflict,
            CommandRefusal::TargetTurnChanged => observed is StaleTarget,
            CommandRefusal::ExecutionFailed => observed is InvalidOperation,
        },
        _ => true,
    }
}

pub open spec fn command_custody_failure_rule(
    error: &CommandAuthorizationError,
    result: CustodyFailure,
) -> bool {
    &&& (result is Revoked) == (error is Revoked)
    &&& (result is Unavailable) == (error is Unavailable)
    &&& (result is RenewalRequired) == (error is RenewalRequired)
}

pub open spec fn authority_failure_rule(observed: AuthorityFailure, result: AuthorityFailurePlan) -> bool {
    let missing = observed is AccessTargetMissing || observed is StoreTargetMissing;
    let revoked = observed is AccessDenied || observed == AuthorityFailure::Custody(CustodyFailure::Revoked);
    &&& result is AgentUnavailable ==> missing
    &&& result is AuthorityRevoked ==> revoked
    &&& result is Retry ==> !(missing || revoked)
}

pub open spec fn custody_label_rule(observed: CustodyFailure, result: &str) -> bool {
    &&& observed is Revoked ==> result@ == "custody_revoked"@
    &&& observed is Unavailable ==> result@ == "custody_unavailable"@
    &&& observed is RenewalRequired ==> result@ == "custody_renewal_required"@
}

pub open spec fn revival_guard_rule(present: bool, observed: Option<CustodyFailure>, result: RevivalGuardPlan) -> bool {
    let revoked = observed == Some(CustodyFailure::Revoked);
    &&& result is AuthorityRevoked ==> !present
    &&& result is Continue ==> present && observed is None
    &&& result is AgentUnavailable ==> present && revoked
    &&& result is AuthorityUnavailable ==> present && observed is Some && !revoked
}

pub open spec fn revival_source_route_rule<G>(
    continuation: bool,
    guard: Option<G>,
    result: RevivalSourceRoute<G>,
) -> bool {
    match result {
        RevivalSourceRoute::Ordinary => !continuation,
        RevivalSourceRoute::Check(source) => continuation && guard == Some(source),
        RevivalSourceRoute::MissingGuard => continuation && guard is None,
    }
}

pub open spec fn preparation_gate_rule(valid: bool, awaiting_claim: bool, expired: bool, result: PreparationGate) -> bool {
    &&& result is InvalidCommand ==> !valid
    &&& result is ClaimChanged ==> valid && (!awaiting_claim || expired)
    &&& result is Authorize ==> valid && awaiting_claim && !expired
}

pub open spec fn preparation_readiness_failure_rule<R>(observed: &PreparationReadiness<R>, result: &PreparationFailure<R>) -> bool {
    match result {
        PreparationFailure::Rejected(actual) => match observed { PreparationReadiness::Refused(reason) => *actual == *reason, _ => false },
        PreparationFailure::StateChanged => observed is Waiting,
        PreparationFailure::AuthorityUnavailable => observed is Retry,
        PreparationFailure::DependencyUnavailable => false,
    }
}

pub open spec fn context_failure_rule<B>(observed: &ContextFailure<B>, result: &PreparationFailure<CommandRefusal<B>>) -> bool {
    match result {
        PreparationFailure::Rejected(reason) => match reason {
            CommandRefusal::AuthorityRevoked => observed is Forbidden,
            CommandRefusal::AgentUnavailable => observed is AgentUnavailable,
            CommandRefusal::CredentialSetup => observed is CredentialSetupRequired,
            CommandRefusal::Connections => observed is ConnectionsRequired,
            CommandRefusal::ExecutionFailed => observed is Corrupt,
            CommandRefusal::Budget(actual) => match observed { ContextFailure::Budget(expected) => *actual == *expected, _ => false },
            _ => false,
        },
        PreparationFailure::StateChanged => observed is ChangingLifecycle,
        PreparationFailure::DependencyUnavailable => observed is DependencyUnavailable,
        PreparationFailure::AuthorityUnavailable => false,
    }
}

pub open spec fn command_refusal_code_rule(
    reason: CommandRefusal<BudgetError>,
    result: CommandFailureCode,
) -> bool {
    match reason {
        CommandRefusal::Budget(budget) => command_from_budget_rule(budget, result),
        CommandRefusal::SessionCapacity => result is SessionCapacityUnavailable,
        CommandRefusal::CredentialSetup => result is CredentialSetupRequired,
        CommandRefusal::Connections => result is ConnectionsRequired,
        CommandRefusal::AuthorityRevoked => result is AuthorityRevoked,
        CommandRefusal::AgentUnavailable => result is AgentUnavailable,
        CommandRefusal::TargetTurnChanged => result is TargetTurnChanged,
        CommandRefusal::ExecutionFailed => result is ExecutionFailed,
    }
}

pub open spec fn preparation_error_result_rule(
    plan: PreparationFailure<CommandFailureCode>,
    result: CommandPreparationError,
) -> bool {
    match result {
        CommandPreparationError::Rejected(code) => plan == PreparationFailure::Rejected(code),
        CommandPreparationError::StateChanged => plan is StateChanged,
        CommandPreparationError::AuthorityUnavailable => plan is AuthorityUnavailable,
        CommandPreparationError::DependencyUnavailable => plan is DependencyUnavailable,
        CommandPreparationError::TimedOut => false,
    }
}

pub open spec fn command_lineage_result_rule(
    observed: LineageReadiness,
    result: Result<(), CommandReadiness>,
) -> bool {
    match result {
        Ok(()) => observed is Eligible,
        Err(CommandReadiness::NeedsPreparation) => observed is NeedsPreparation,
        Err(CommandReadiness::WaitingForActiveTurn) => observed is WaitingForActiveTurn,
        Err(CommandReadiness::Reject(CommandFailureCode::AgentUnavailable)) => observed is Unavailable,
        Err(CommandReadiness::Reject(CommandFailureCode::TargetTurnChanged)) => observed is TargetTurnChanged,
        Err(_) => false,
    }
}

} // verus!
