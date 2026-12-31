use cma_sandbox_domain::agent_operation::confirmation::{
    confirm_operation_delivery, OperationConfirmation,
};
use cma_sandbox_domain::agent_operation::{AgentOperationDelivery, AgentOperationFailure};
use cma_sandbox_domain::SandboxModelError;
use vstd::prelude::*;

verus! {

pub fn check_operation_confirmation(
    mut state: AgentOperationDelivery,
    mut stamp: Option<String>,
    mut failed_at: Option<String>,
    mut failure: Option<AgentOperationFailure>,
    at: String,
    kind: OperationConfirmation,
) {
    let ghost prior = (state, stamp, failed_at, failure);
    let ghost confirmed_at = at;
    let outcome = confirm_operation_delivery(
        kind, &mut state, &mut stamp, &mut failed_at, &mut failure, at,
    );
    let ghost allowed = prior.0 is DispatchFenced || prior.0 is RecoveryRequired
        || (prior.0 is WriteConfirmed && kind is Execution);
    let ghost obeys = if allowed {
        &&& outcome == Ok::<(), SandboxModelError>(())
        &&& state == if kind is Write { AgentOperationDelivery::WriteConfirmed } else { AgentOperationDelivery::ExecutionObserved }
        &&& stamp == Some(confirmed_at)
        &&& failed_at is None
        &&& failure is None
    } else {
        &&& outcome == Err::<(), SandboxModelError>(SandboxModelError::InvalidValue {
            field: if kind is Write { "agent.operation.write" } else { "agent.operation.execution" },
        })
        &&& (state, stamp, failed_at, failure) == prior
    };
    assert(obeys); // checks operation_confirmation_rule with agent_operation_confirmation_client::check_operation_confirmation in agent_operation_delivery::operation_confirmations_keep_the_original_stamps_and_refusals
}

} // verus!
