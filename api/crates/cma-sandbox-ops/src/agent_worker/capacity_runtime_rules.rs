//! Select the exact next step of restricted Agent recovery.
use cma_runtime_wire::agent_capacity_recovery::{CapacityRecoveryError, ConfirmedAgentState};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("capacity_runtime_rules_spec.rs");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum NativeRecoveryDisposition {
    Unavailable,
    Conflict,
    InvalidEvidence,
}

// Rule — Preserve the restricted provider's known identity and evidence refusals.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_provider_error_rule(error, result)))]
pub fn recovery_provider_error(error: CapacityRecoveryError) -> NativeRecoveryDisposition {
    use CapacityRecoveryError::*;
    match error {
        Unsupported | Unavailable => NativeRecoveryDisposition::Unavailable,
        IdentityConflict => NativeRecoveryDisposition::Conflict,
        StateUnconfirmed | OutputUnconfirmed => NativeRecoveryDisposition::InvalidEvidence,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum NativeRecoveryState {
    Idle,
    Working,
    WaitingApproval,
}

// Rule — Preserve the provider's exact confirmed state category.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_native_state_rule(state, result)))]
pub fn recovery_native_state(state: &ConfirmedAgentState) -> NativeRecoveryState {
    use ConfirmedAgentState::*;
    match state {
        Idle => NativeRecoveryState::Idle,
        Working { .. } => NativeRecoveryState::Working,
        WaitingApproval { .. } => NativeRecoveryState::WaitingApproval,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RecoveryActivationStep {
    Rollback,
    Activated,
}

// Rule — A staged writer is kept only after its original publication succeeds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_activation_step_rule(publication, result)))]
pub fn recovery_activation_step<E>(publication: Result<(), E>) -> RecoveryActivationStep {
    match publication {
        Ok(()) => RecoveryActivationStep::Activated,
        Err(_) => RecoveryActivationStep::Rollback,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RecoveryCompletedStep {
    Reattach,
    AlreadyActive,
}

// Rule — Only the registry's current exact match can skip a new restricted attach.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_completed_step_rule(active, result)))]
pub fn recovery_completed_step(active: bool) -> RecoveryCompletedStep {
    if active {
        RecoveryCompletedStep::AlreadyActive
    } else {
        RecoveryCompletedStep::Reattach
    }
}
