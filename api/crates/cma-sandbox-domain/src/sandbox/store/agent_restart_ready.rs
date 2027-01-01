use cma_runtime_wire::wire::v4::RestartAgentResponse;
use cma_types::seconds_from_rfc3339;

use crate::agent::Agent;
use crate::lease::ActiveOpLease;
use crate::status::AgentStatus;
use crate::store::SandboxStoreError;

use super::agent_restart_guard::{owner_restart_guard, RestartReceipt, RestartState};

/// Build Ready after the receiver reopens the admitted Agent on its original
/// conversation. The store must also verify the pinned request, fence the
/// parents, and commit the receipt in the same transaction.
// formal: no decision — Read the time before the key of the lease is built, then check the receipt, then publish.
pub fn owner_restart_ready(
    agent: &Agent,
    lease: &ActiveOpLease,
    response: &RestartAgentResponse,
    at: String,
) -> Result<Agent, SandboxStoreError> {
    // Keep timestamp refusal before constructing the key from the existing lease.
    seconds_from_rfc3339(&at).ok_or(SandboxStoreError::Conflict)?;
    check_restart_receipt(agent, lease, response, &at)?;
    publish_ready(agent, at)
}

// formal: core — Pass the stored Agent, the lease and the receipt with the key of this restart. | sandbox::store::agent_restart_guard::owner_restart_guard
fn check_restart_receipt(
    agent: &Agent,
    lease: &ActiveOpLease,
    response: &RestartAgentResponse,
    at: &str,
) -> Result<(), SandboxStoreError> {
    let reopened = &response.receipt.reopened;
    let effect = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("restart_agent");
    owner_restart_guard(
        RestartState {
            status: agent.status,
            held_lease: agent.operation_lease(),
            fence: agent.operation_fence(),
            agent_id: agent.id.as_str(),
            conversation_id: agent.conversation.conversation_id.as_deref(),
            runtime_generation: agent.conversation.runtime_generation,
            active_turn: agent.conversation.active_turn,
            stop_requested: agent.requested_stop_reason.is_some(),
            updated_at: &agent.updated_at,
        },
        lease,
        RestartReceipt {
            fence: response.authority_fence,
            effect_key: &response.receipt.rt_op_id,
            agent_id: reopened.agent_id.as_str(),
            conversation_id: reopened.conversation_id.0.as_ref(),
        },
        effect.as_str(),
        at,
    )
    .then_some(())
    .ok_or(SandboxStoreError::Conflict)
}

// formal: no decision — Move a copy of the Agent to Ready, keep the time and settle its work.
fn publish_ready(agent: &Agent, at: String) -> Result<Agent, SandboxStoreError> {
    let mut ready = agent.clone();
    ready
        .transition(AgentStatus::Ready, at.clone(), None)
        .map_err(|_| SandboxStoreError::Conflict)?;
    ready.ready_at = Some(at.clone());
    ready.work.cleanup_debt.clear();
    ready.work.settle(at);
    Ok(ready)
}
