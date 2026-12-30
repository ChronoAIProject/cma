use cma_runtime_wire::wire::v4::RestartAgentResponse;
use cma_types::seconds_from_rfc3339;

use crate::agent::Agent;
use crate::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::status::AgentStatus;
use crate::store::SandboxStoreError;

/// Build Ready after the receiver reopens the admitted Agent on its original
/// conversation. The store must also verify the pinned request, fence the
/// parents, and commit the receipt in the same transaction.
// formal: open — Prove exact restart custody and the Ready publication projection. | owner_restart_ready_rule
pub fn owner_restart_ready(
    agent: &Agent,
    lease: &ActiveOpLease,
    response: &RestartAgentResponse,
    at: String,
) -> Result<Agent, SandboxStoreError> {
    let appended = seconds_from_rfc3339(&at).ok_or(SandboxStoreError::Conflict)?;
    let reopened = &response.receipt.reopened;
    let effect = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("restart_agent");
    if agent.status != AgentStatus::Restarting
        || agent.operation_lease() != Some(lease)
        || agent.operation_fence() != lease.op_fence
        || lease.op_kind != MajorOpKind::RestartAgent
        || lease.phase != OpExecPhase::Executing
        || lease.op_fence == 0
        || response.authority_fence != lease.op_fence
        || response.receipt.rt_op_id != effect.as_str()
        || reopened.agent_id.as_str() != agent.id.as_str()
        || agent.conversation.conversation_id.as_deref()
            != Some(reopened.conversation_id.0.as_ref())
        || agent
            .conversation
            .runtime_generation
            .is_none_or(|generation| generation == 0)
        || agent.conversation.active_turn.is_some()
        || agent.requested_stop_reason.is_some()
        || seconds_from_rfc3339(&agent.updated_at).is_none_or(|updated| appended < updated)
    {
        return Err(SandboxStoreError::Conflict);
    }

    let mut ready = agent.clone();
    ready
        .transition(AgentStatus::Ready, at.clone(), None)
        .map_err(|_| SandboxStoreError::Conflict)?;
    ready.ready_at = Some(at.clone());
    ready.work.cleanup_debt.clear();
    ready.work.settle(at);
    Ok(ready)
}
