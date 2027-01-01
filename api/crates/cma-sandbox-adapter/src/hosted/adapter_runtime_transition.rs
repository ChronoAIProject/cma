//! Provider preconditions for a single admitted runtime.
use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_contract::runtime::{RuntimeTransitionAction, RuntimeTransitionPermit};

// formal: blocked — Read the original typed permit. | Wire action equality | transition_identity compares the exact runtime and generation with both preconditions. | hosted_transition::permit_rejects_drift
pub fn matches_permit(
    handle: &RuntimeHandle,
    generation: u64,
    permit: &RuntimeTransitionPermit<RuntimeHandle>,
    action: Option<RuntimeTransitionAction>,
) -> bool {
    super::adapter_access::transition_identity(
        &permit.runtime.0,
        &handle.0,
        permit.generation,
        generation,
        action.is_none_or(|expected| permit.action == expected),
        &permit.controller_uid,
        &permit.resource_version,
    )
}

use super::adapter::{mutation_receipt, Refusal};
use cma_runtime_wire::wire::v4::{
    AgentReopenOutcome, RestoreAndReopenBatchRequest, RestoreAndReopenBatchResponse,
};
use std::collections::BTreeMap;
// formal: blocked — Retain the complete slot map across provider dispatch. | Ordered Wire key map and transport future | mutation_receipt binds the reply, and removing each entry exactly once detects omissions, changes and duplicate slots. | restore_preflight_tests
pub async fn reopen<E: From<Refusal>>(
    request: &RestoreAndReopenBatchRequest,
    dispatch: impl AsyncFnOnce() -> Result<RestoreAndReopenBatchResponse, E>,
) -> Result<RestoreAndReopenBatchResponse, E> {
    let mut expected = BTreeMap::new();
    for agent in &request.request.agents {
        if expected
            .insert(&agent.agent_id, &agent.conversation_id)
            .is_some()
        {
            return Err(Refusal::Rejected("reopen batch repeats an agent slot").into());
        }
    }
    let response = dispatch().await?;
    mutation_receipt(
        request.authority_fence,
        &request.request.rt_op_id,
        response.authority_fence,
        &response.receipt.rt_op_id,
    )?;
    for outcome in &response.receipt.agents {
        let valid = match outcome {
            AgentReopenOutcome::Reopened(agent) => expected
                .remove(&agent.agent_id)
                .is_some_and(|id| id == &agent.conversation_id),
            AgentReopenOutcome::AgentFault(agent) => {
                expected.remove(&agent.agent_id).is_some() && !agent.code.is_empty()
            }
        };
        if !valid {
            return Err(Refusal::Rejected("reopen batch returned an invalid agent outcome").into());
        }
    }
    if !expected.is_empty() {
        return Err(Refusal::Rejected("reopen batch omitted an agent outcome").into());
    }
    Ok(response)
}
