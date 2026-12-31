use cma_sandbox_domain::agent_operation::terminal_delivery::{
    record_operation_terminal_delivery, OperationTerminalDisposition,
};
use cma_sandbox_domain::agent_operation::{AgentOperationDelivery, AgentOperationFailure};
use cma_sandbox_domain::SandboxModelError;
use vstd::prelude::*;

verus! {

pub fn check_operation_terminal_delivery(
    mut state: AgentOperationDelivery,
    mut failed_at: Option<String>,
    mut failure: Option<AgentOperationFailure>,
    disposition: OperationTerminalDisposition,
    observed: AgentOperationFailure,
) {
    let ghost prior = (state, failed_at, failure);
    let ghost recorded = observed;
    let outcome = record_operation_terminal_delivery(
        disposition, &mut state, &mut failed_at, &mut failure, observed,
    );
    let ghost preserves = if prior.0 is DispatchFenced || (prior.0 is RecoveryRequired && disposition is RuntimeLost) {
        &&& outcome == Ok::<(), SandboxModelError>(())
        &&& state == match disposition {
            OperationTerminalDisposition::PreWriteFailed => AgentOperationDelivery::PreWriteFailed,
            OperationTerminalDisposition::RecoveryRequired => AgentOperationDelivery::RecoveryRequired,
            OperationTerminalDisposition::RuntimeLost => AgentOperationDelivery::RuntimeLost,
        }
        &&& failed_at is Some && failed_at->0@ == recorded.occurred_at@
        &&& failure == Some(recorded)
    } else {
        &&& (state, failed_at, failure) == prior
        &&& outcome == Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: "agent.operation.state" })
    };
    assert(preserves); // checks operation_terminal_delivery_rule with agent_operation_terminal_delivery_client::check_operation_terminal_delivery in agent_operation_delivery::operation_terminal_delivery_preserves_original_failure_and_refusals
}

} // verus!
