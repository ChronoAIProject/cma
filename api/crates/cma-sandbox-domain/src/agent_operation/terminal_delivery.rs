use super::failure::build_operation_failure;
use super::{AgentOperationDelivery, AgentOperationFailure};
use crate::SandboxModelError;
use crate::agent_operation_delivery::{OperationDeliveryAction, permits_operation_delivery};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("terminal_delivery_spec.rs");

/// Which observation ends custody of the original dispatch attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperationTerminalDisposition {
    PreWriteFailed,
    RecoveryRequired,
    RuntimeLost,
}

/// Publish the actual failure and its timestamp only after the current delivery permits it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operation_terminal_delivery_rule(disposition,
    (*old(state), *old(failed_at), *old(failure)),
    (*final(state), *final(failed_at), *final(failure)),
    observed_failure, result,
)))]
pub fn record_operation_terminal_delivery(
    disposition: OperationTerminalDisposition,
    state: &mut AgentOperationDelivery,
    failed_at: &mut Option<String>,
    failure: &mut Option<AgentOperationFailure>,
    observed_failure: AgentOperationFailure,
) -> Result<(), SandboxModelError> {
    let (action, next) = match disposition {
        OperationTerminalDisposition::PreWriteFailed => (
            OperationDeliveryAction::FailOrRequireRecovery,
            AgentOperationDelivery::PreWriteFailed,
        ),
        OperationTerminalDisposition::RecoveryRequired => (
            OperationDeliveryAction::FailOrRequireRecovery,
            AgentOperationDelivery::RecoveryRequired,
        ),
        OperationTerminalDisposition::RuntimeLost => (
            OperationDeliveryAction::HoldDispatch,
            AgentOperationDelivery::RuntimeLost,
        ),
    };
    if !permits_operation_delivery(*state, action) {
        return Err(SandboxModelError::InvalidValue {
            field: "agent.operation.state",
        });
    }
    *state = next;
    *failed_at = Some(observed_failure.occurred_at.clone());
    *failure = Some(observed_failure);
    Ok(())
}

/// Publish the exact pre-write failure after the retired-link eligibility check.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retired_prompt_failure_publication_rule(
    *old(failure), *final(state), *final(failed_at), *final(failure), at, result,
)))]
pub fn record_retired_prompt_failure(
    state: &mut AgentOperationDelivery,
    failed_at: &mut Option<String>,
    failure: &mut Option<AgentOperationFailure>,
    at: String,
) -> Result<(), SandboxModelError> {
    *state = AgentOperationDelivery::PreWriteFailed;
    *failed_at = Some(at.clone());
    let recorded = build_operation_failure(
        "input_not_written".to_owned(),
        "the retired conversation link refused this prompt before writing it".to_owned(),
        at,
    )?;
    *failure = Some(recorded);
    Ok(())
}
