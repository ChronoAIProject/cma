//! Decisions over errors observed during command execution and preparation.

use cma_conversation_domain::command_preparation_error::CommandPreparationError;
use cma_conversation_domain::command_readiness::CommandReadiness;
use cma_sandbox_domain::agent_access_records::CommandAuthorizationError;
use cma_sandbox_domain::budget_error::BudgetError;
use cma_sandbox_domain::command_failure_code::{command_failure_from_budget, CommandFailureCode};
use cma_sandbox_domain::readiness::LineageReadiness;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("failure_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandRefusal<B> {
    Budget(B),
    SessionCapacity,
    CredentialSetup,
    Connections,
    AuthorityRevoked,
    AgentUnavailable,
    TargetTurnChanged,
    ExecutionFailed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum OperationFailure<B> {
    AttachmentUnavailable,
    Budget(B),
    CapacityUnavailable,
    CredentialSetupRequired,
    ConnectionsRequired,
    Forbidden,
    MissingAgent,
    StatusConflict { live: bool },
    StaleTarget,
    InvalidOperation,
    Temporary,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttemptFailure<B> {
    Retry,
    RetryAttachment,
    Reject(CommandRefusal<B>),
}

// Rule — Refuse permanent operation errors with the exact reason and retry only transient failures.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operation_failure_rule(&observed, &result)))]
pub fn operation_failure<B: Copy>(observed: OperationFailure<B>) -> AttemptFailure<B> {
    use CommandRefusal as Refusal;
    let rejection = match observed {
        OperationFailure::AttachmentUnavailable => return AttemptFailure::RetryAttachment,
        OperationFailure::Budget(reason) => Refusal::Budget(reason),
        OperationFailure::CapacityUnavailable => Refusal::SessionCapacity,
        OperationFailure::CredentialSetupRequired => Refusal::CredentialSetup,
        OperationFailure::ConnectionsRequired => Refusal::Connections,
        OperationFailure::Forbidden => Refusal::AuthorityRevoked,
        OperationFailure::MissingAgent | OperationFailure::StatusConflict { live: false } => {
            Refusal::AgentUnavailable
        }
        OperationFailure::StaleTarget => Refusal::TargetTurnChanged,
        OperationFailure::InvalidOperation => Refusal::ExecutionFailed,
        OperationFailure::Temporary | OperationFailure::StatusConflict { live: true } => {
            return AttemptFailure::Retry
        }
    };
    AttemptFailure::Reject(rejection)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CustodyFailure {
    Revoked,
    Unavailable,
    RenewalRequired,
}

// Rule — Keep the original unavailable, revoked or renewal-required observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_custody_failure_rule(error, result)))]
pub fn project_custody_failure(error: &CommandAuthorizationError) -> CustodyFailure {
    match error {
        CommandAuthorizationError::Revoked => CustodyFailure::Revoked,
        CommandAuthorizationError::Unavailable => CustodyFailure::Unavailable,
        CommandAuthorizationError::RenewalRequired => CustodyFailure::RenewalRequired,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthorityFailurePlan {
    Retry,
    AgentUnavailable,
    AuthorityRevoked,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum AuthorityFailure {
    Custody(CustodyFailure),
    AccessTargetMissing,
    StoreTargetMissing,
    AccessRevalidationRequired,
    AccessDenied,
    DependencyUnavailable,
}

// Rule — Unavailable or renewable authority retries, a missing target refuses, and revoked custody refuses independently of access.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authority_failure_rule(observed, result)))]
pub fn authority_failure(observed: AuthorityFailure) -> AuthorityFailurePlan {
    match observed {
        AuthorityFailure::AccessTargetMissing | AuthorityFailure::StoreTargetMissing => {
            AuthorityFailurePlan::AgentUnavailable
        }
        AuthorityFailure::AccessDenied | AuthorityFailure::Custody(CustodyFailure::Revoked) => {
            AuthorityFailurePlan::AuthorityRevoked
        }
        _ => AuthorityFailurePlan::Retry,
    }
}

// Rule — Preserve the exact diagnostic tag of the custody observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures custody_label_rule(observed, result)))]
pub fn custody_label(observed: CustodyFailure) -> &'static str {
    match observed {
        CustodyFailure::Revoked => "custody_revoked",
        CustodyFailure::Unavailable => "custody_unavailable",
        CustodyFailure::RenewalRequired => "custody_renewal_required",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RevivalGuardPlan {
    Continue,
    AuthorityRevoked,
    AgentUnavailable,
    AuthorityUnavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RevivalSourceRoute<G> {
    Ordinary,
    Check(G),
    MissingGuard,
}

// Rule — Only a continuation needs a guard, and it must check the original guard.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revival_source_route_rule(continuation, guard, result)))]
pub fn revival_source_route<G>(continuation: bool, guard: Option<G>) -> RevivalSourceRoute<G> {
    match (continuation, guard) {
        (false, _) => RevivalSourceRoute::Ordinary,
        (true, Some(source)) => RevivalSourceRoute::Check(source),
        (true, None) => RevivalSourceRoute::MissingGuard,
    }
}

// Rule — Missing and revoked revival guards have different refusals, and an uncertain check defers.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revival_guard_rule(present, observed, result)))]
pub fn revival_guard_plan(present: bool, observed: Option<CustodyFailure>) -> RevivalGuardPlan {
    if !present {
        RevivalGuardPlan::AuthorityRevoked
    } else {
        match observed {
            None => RevivalGuardPlan::Continue,
            Some(CustodyFailure::Revoked) => RevivalGuardPlan::AgentUnavailable,
            Some(CustodyFailure::Unavailable | CustodyFailure::RenewalRequired) => {
                RevivalGuardPlan::AuthorityUnavailable
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreparationGate {
    InvalidCommand,
    ClaimChanged,
    Authorize,
}

// Rule — Invalid durable input refuses before an unclaimed or expired command can reach revival authorization.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures preparation_gate_rule(valid, awaiting_claim, expired, result)))]
pub fn preparation_gate(valid: bool, awaiting_claim: bool, expired: bool) -> PreparationGate {
    if !valid {
        PreparationGate::InvalidCommand
    } else if !awaiting_claim || expired {
        PreparationGate::ClaimChanged
    } else {
        PreparationGate::Authorize
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreparationFailure<R> {
    Rejected(R),
    StateChanged,
    AuthorityUnavailable,
    DependencyUnavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PreparationReadiness<R> {
    Refused(R),
    Waiting,
    Retry,
}

// Rule — Preparation carries the exact refusal, distinguishes a changed state and preserves the authority retry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures preparation_readiness_failure_rule(&observed, &result)))]
pub fn preparation_readiness_failure<R: Copy>(
    observed: PreparationReadiness<R>,
) -> PreparationFailure<R> {
    match observed {
        PreparationReadiness::Refused(reason) => PreparationFailure::Rejected(reason),
        PreparationReadiness::Waiting => PreparationFailure::StateChanged,
        PreparationReadiness::Retry => PreparationFailure::AuthorityUnavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ContextFailure<B> {
    Forbidden,
    AgentUnavailable,
    CredentialSetupRequired,
    ConnectionsRequired,
    Corrupt,
    Budget(B),
    ChangingLifecycle,
    DependencyUnavailable,
}

// Rule — Preparation refuses permanent context errors with their original reason and defers busy lifecycle work.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures context_failure_rule(&observed, &result)))]
pub fn context_failure<B: Copy>(
    observed: ContextFailure<B>,
) -> PreparationFailure<CommandRefusal<B>> {
    use CommandRefusal as Refusal;
    let rejection = match observed {
        ContextFailure::Forbidden => Refusal::AuthorityRevoked,
        ContextFailure::AgentUnavailable => Refusal::AgentUnavailable,
        ContextFailure::CredentialSetupRequired => Refusal::CredentialSetup,
        ContextFailure::ConnectionsRequired => Refusal::Connections,
        ContextFailure::Corrupt => Refusal::ExecutionFailed,
        ContextFailure::Budget(reason) => Refusal::Budget(reason),
        ContextFailure::ChangingLifecycle => return PreparationFailure::StateChanged,
        ContextFailure::DependencyUnavailable => return PreparationFailure::DependencyUnavailable,
    };
    PreparationFailure::Rejected(rejection)
}

// Rule — Return the original permanent command failure and the canonical budget projection.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_refusal_code_rule(reason, result)))]
pub fn project_command_refusal(reason: CommandRefusal<BudgetError>) -> CommandFailureCode {
    match reason {
        CommandRefusal::Budget(reason) => command_failure_from_budget(reason),
        CommandRefusal::SessionCapacity => CommandFailureCode::SessionCapacityUnavailable,
        CommandRefusal::CredentialSetup => CommandFailureCode::CredentialSetupRequired,
        CommandRefusal::Connections => CommandFailureCode::ConnectionsRequired,
        CommandRefusal::AuthorityRevoked => CommandFailureCode::AuthorityRevoked,
        CommandRefusal::AgentUnavailable => CommandFailureCode::AgentUnavailable,
        CommandRefusal::TargetTurnChanged => CommandFailureCode::TargetTurnChanged,
        CommandRefusal::ExecutionFailed => CommandFailureCode::ExecutionFailed,
    }
}

// Rule — Preserve the exact retry class or rejected command code from the preparation plan.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures preparation_error_result_rule(plan, result)))]
pub fn project_preparation_failure(
    plan: PreparationFailure<CommandFailureCode>,
) -> CommandPreparationError {
    match plan {
        PreparationFailure::Rejected(code) => CommandPreparationError::Rejected(code),
        PreparationFailure::StateChanged => CommandPreparationError::StateChanged,
        PreparationFailure::AuthorityUnavailable => CommandPreparationError::AuthorityUnavailable,
        PreparationFailure::DependencyUnavailable => CommandPreparationError::DependencyUnavailable,
    }
}

// Rule — Preserve eligible lineage, preparation and turn wait, and return the exact terminal command refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_lineage_result_rule(observed, result)))]
pub fn command_lineage_result(observed: LineageReadiness) -> Result<(), CommandReadiness> {
    match observed {
        LineageReadiness::Unavailable => Err(CommandReadiness::Reject(
            CommandFailureCode::AgentUnavailable,
        )),
        LineageReadiness::NeedsPreparation => Err(CommandReadiness::NeedsPreparation),
        LineageReadiness::WaitingForActiveTurn => Err(CommandReadiness::WaitingForActiveTurn),
        LineageReadiness::TargetTurnChanged => Err(CommandReadiness::Reject(
            CommandFailureCode::TargetTurnChanged,
        )),
        LineageReadiness::Eligible => Ok(()),
    }
}
