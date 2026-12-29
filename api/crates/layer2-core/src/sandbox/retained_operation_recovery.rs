//! Recovery plans for operations retained across a writer replacement.
#![allow(unexpected_cfgs)] // The standalone verifier supplies verus_keep_ghost.
use super::{AgentOperationDelivery, AgentOperationKind};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub(super) enum ReplayEvidence {
    Pending,
    ExactReceipt,
    ContextIdentityChanged,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) enum RecoveryAction {
    None,
    ObserveTurn,
    ObserveInterrupt,
    ReplaySettings,
    ReplayContext,
    ConfirmSettings,
    ConfirmContext,
    RetireContext,
}

#[cfg(verus_keep_ghost)]
include!("retained_operation_recovery_spec.rs");

/// Replay only absolute operations. Turn inputs can be resolved by retained
/// output or a certified terminal disposition, never by resending input here.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures recovery_plan_is(kind, delivery, evidence, result),
))]
pub(super) fn retained_recovery(
    kind: AgentOperationKind,
    delivery: AgentOperationDelivery,
    evidence: ReplayEvidence,
) -> RecoveryAction {
    match delivery {
        AgentOperationDelivery::WriteConfirmed
        | AgentOperationDelivery::ExecutionObserved
        | AgentOperationDelivery::PreWriteFailed
        | AgentOperationDelivery::RuntimeLost => return RecoveryAction::None,
        AgentOperationDelivery::DispatchFenced | AgentOperationDelivery::RecoveryRequired => {}
    }
    match (kind, evidence) {
        (
            AgentOperationKind::SendMessage
            | AgentOperationKind::Steer
            | AgentOperationKind::AnswerApproval,
            _,
        ) => RecoveryAction::ObserveTurn,
        (AgentOperationKind::Interrupt, _) => RecoveryAction::ObserveInterrupt,
        (AgentOperationKind::UpdateSettings, ReplayEvidence::ExactReceipt) => {
            RecoveryAction::ConfirmSettings
        }
        (
            AgentOperationKind::UpdateSettings,
            ReplayEvidence::Pending | ReplayEvidence::ContextIdentityChanged,
        ) => RecoveryAction::ReplaySettings,
        (AgentOperationKind::RefreshContext, ReplayEvidence::Pending) => {
            RecoveryAction::ReplayContext
        }
        (AgentOperationKind::RefreshContext, ReplayEvidence::ExactReceipt) => {
            RecoveryAction::ConfirmContext
        }
        (AgentOperationKind::RefreshContext, ReplayEvidence::ContextIdentityChanged) => {
            RecoveryAction::RetireContext
        }
    }
}
