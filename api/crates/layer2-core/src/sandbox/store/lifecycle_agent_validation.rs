use std::collections::BTreeSet;

use crate::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use crate::sandbox::{
    Agent, AgentLogKind, AgentOperationRecord, AgentStatus, Sandbox, SandboxStatus,
};

use super::lifecycle_event_validation::validate_lifecycle_events;
use super::{
    SandboxLifecycleAgentMutation, SandboxLifecycleAgentScope, SandboxLifecycleMutation,
    SandboxStoreError,
};

pub(super) fn validate_lifecycle_agent_phase(
    current: &Sandbox,
    agents: &[(Agent, u64)],
    mutation: &SandboxLifecycleMutation,
    touched: &BTreeSet<crate::AgentId>,
) -> Result<(), SandboxStoreError> {
    let next = &mutation.sandbox;
    let admission = next.in_flight_operation().filter(|lease| {
        lease.op_kind == MajorOpKind::PauseSandbox
            && lease.phase == OpExecPhase::Executing
            && current.status == SandboxStatus::Active
            && current
                .validate_operation_successor(lease, MajorOpKind::PauseSandbox)
                .is_ok()
    });
    let publication = current.in_flight_operation().filter(|lease| {
        matches!(
            lease.op_kind,
            MajorOpKind::ReviveSandbox | MajorOpKind::UpdateSandboxImage
        ) && lease.phase == OpExecPhase::Executing
            && next.status == SandboxStatus::Active
            && next.operation_lease() == Some(lease)
    });
    let operation = admission.or(publication).map(|lease| lease.op_kind);
    match operation {
        Some(MajorOpKind::PauseSandbox) => {
            let live = agents
                .iter()
                .filter(|(agent, _)| agent.status.is_live())
                .map(|(agent, _)| agent.id.clone())
                .collect::<BTreeSet<_>>();
            if mutation.agent_scope != SandboxLifecycleAgentScope::AllLive || *touched != live {
                return Err(invalid("pause requires the exact live Agent set"));
            }
        }
        Some(_) => {
            let participants = agents
                .iter()
                .filter(|(agent, _)| current.restores_agent(agent))
                .map(|(agent, _)| agent.id.clone())
                .collect::<BTreeSet<_>>();
            if mutation.agent_scope == SandboxLifecycleAgentScope::Touched
                || *touched != participants
            {
                return Err(invalid("reopen requires the exact retained Agent set"));
            }
        }
        None => {
            if mutation.agent_scope != SandboxLifecycleAgentScope::Touched || !touched.is_empty() {
                return Err(invalid("sandbox-only lifecycle mutation changed Agents"));
            }
            if next.status == SandboxStatus::Active
                && current.status == SandboxStatus::Pausing
                && agents
                    .iter()
                    .any(|(agent, _)| agent.status == AgentStatus::Paused)
            {
                return Err(invalid("pause cancellation left parked Agents"));
            }
        }
    }

    for change in &mutation.agents {
        let stored = agents
            .iter()
            .find_map(|(agent, _)| (agent.id == change.agent.id).then_some(agent))
            .ok_or(SandboxStoreError::NotFound)?;
        if stored.conversation.settings != change.agent.conversation.settings {
            return Err(invalid(
                "lifecycle cannot change owner conversation settings",
            ));
        }
        if operation == Some(MajorOpKind::PauseSandbox) {
            validate_pause(stored, change)?;
        } else {
            validate_reopen(next, stored, change)?;
        }
    }
    validate_lifecycle_events(current, mutation, operation)
}

fn validate_pause(
    current: &Agent,
    change: &SandboxLifecycleAgentMutation,
) -> Result<(), SandboxStoreError> {
    let next = &change.agent;
    let mut expected = current.conversation.clone();
    let mut logs = Vec::with_capacity(2);
    logs.extend(expected.interrupt_active_turn());
    expected.turn_timeout = None;
    expected.last_seq = next.conversation.last_seq;
    if current.status != AgentStatus::Paused {
        logs.push(AgentLogKind::StatusChanged {
            from: current.status,
            to: AgentStatus::Paused,
        });
    }
    if next.status != AgentStatus::Paused || next.conversation != expected || change.logs != logs {
        return Err(invalid("pause mutation is not exact"));
    }
    Ok(())
}

fn validate_reopen(
    sandbox: &Sandbox,
    current: &Agent,
    change: &SandboxLifecycleAgentMutation,
) -> Result<(), SandboxStoreError> {
    let next = &change.agent;
    if next.status == AgentStatus::Failed {
        let mut expected = current.conversation.clone();
        expected.last_seq = next.conversation.last_seq;
        if current.status != AgentStatus::Paused
            || current.conversation.active_turn.is_some()
            || blocking_operation(current)
            || next.failure.is_none()
            || next.conversation != expected
            || change.logs
                != [AgentLogKind::StatusChanged {
                    from: AgentStatus::Paused,
                    to: AgentStatus::Failed,
                }]
        {
            return Err(invalid("failed reopen does not preserve Agent lineage"));
        }
        return Ok(());
    }
    let Some(generation) = next.conversation.runtime_generation else {
        return Err(invalid("conversation reopen has no runtime generation"));
    };
    let expected_logs = vec![
        AgentLogKind::ConversationOpened {
            conversation_id: next
                .conversation
                .conversation_id
                .clone()
                .ok_or_else(|| invalid("conversation reopen has no identity"))?,
            runtime_generation: generation,
        },
        AgentLogKind::StatusChanged {
            from: AgentStatus::Paused,
            to: AgentStatus::Ready,
        },
    ];
    if sandbox
        .runtime
        .as_ref()
        .and_then(|binding| binding.provision_generation)
        != Some(generation)
        || current.status != AgentStatus::Paused
        || current.conversation.active_turn.is_some()
        || blocking_operation(current)
        || next.status != AgentStatus::Ready
        || current.conversation.conversation_id != next.conversation.conversation_id
        || current
            .conversation
            .runtime_generation
            .is_none_or(|current| generation <= current)
        || current.conversation.first_message != next.conversation.first_message
        || current.conversation.active_turn != next.conversation.active_turn
        || current.conversation.operation != next.conversation.operation
        || current.conversation.queued_messages != next.conversation.queued_messages
        || change.logs != expected_logs
    {
        return Err(invalid("conversation-reopen mutation is not exact"));
    }
    Ok(())
}

fn blocking_operation(agent: &Agent) -> bool {
    agent
        .conversation
        .operation
        .as_ref()
        .is_some_and(AgentOperationRecord::blocks_dispatch)
}

const fn invalid(detail: &'static str) -> SandboxStoreError {
    SandboxStoreError::InvalidTransaction(detail)
}
