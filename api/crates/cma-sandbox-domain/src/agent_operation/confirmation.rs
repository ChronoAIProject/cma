use super::{AgentOperationDelivery, AgentOperationFailure};
use crate::SandboxModelError;
use crate::agent_operation_delivery::{OperationDeliveryAction, permits_operation_delivery};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("confirmation_spec.rs");

/// Which stored observation arrived for a retained operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperationConfirmation {
    Write,
    Execution,
}

/// Advance delivery custody and clear failure evidence before the caller validates the record.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operation_confirmation_rule(kind,
    (*old(state), *old(stamp), *old(failed_at), *old(failure)),
    (*final(state), *final(stamp), *final(failed_at), *final(failure)),
    at, result,
)))]
pub fn confirm_operation_delivery(
    kind: OperationConfirmation,
    state: &mut AgentOperationDelivery,
    stamp: &mut Option<String>,
    failed_at: &mut Option<String>,
    failure: &mut Option<AgentOperationFailure>,
    at: String,
) -> Result<(), SandboxModelError> {
    let (action, confirmed, field) = match kind {
        OperationConfirmation::Write => (
            OperationDeliveryAction::ConfirmWrite,
            AgentOperationDelivery::WriteConfirmed,
            "agent.operation.write",
        ),
        OperationConfirmation::Execution => (
            OperationDeliveryAction::ObserveExecution,
            AgentOperationDelivery::ExecutionObserved,
            "agent.operation.execution",
        ),
    };
    if !permits_operation_delivery(*state, action) {
        return Err(SandboxModelError::InvalidValue { field });
    }
    *failed_at = None;
    *failure = None;
    *state = confirmed;
    *stamp = Some(at);
    Ok(())
}
