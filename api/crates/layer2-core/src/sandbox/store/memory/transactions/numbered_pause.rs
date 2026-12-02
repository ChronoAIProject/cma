use super::{Sandbox, SandboxEventKind, SandboxStoreError, State};
use crate::sandbox::store::{
    SandboxLifecycleAgentMutation, SandboxLifecycleAgentScope, SandboxLifecycleMutation,
    SandboxMutationGuard, MAX_SANDBOX_LIFECYCLE_AGENTS,
};
use crate::sandbox::{AgentLogKind, AgentStatus};

pub(super) fn prepare(
    state: &State,
    current: &Sandbox,
    sandbox: Sandbox,
    event: SandboxEventKind,
    at: &str,
) -> Result<SandboxLifecycleMutation, SandboxStoreError> {
    let mut live = state
        .agents
        .values()
        .filter(|agent| agent.sandbox_id == current.id && agent.status.is_live())
        .collect::<Vec<_>>();
    if live.len() > MAX_SANDBOX_LIFECYCLE_AGENTS {
        return Err(SandboxStoreError::Conflict);
    }
    live.sort_unstable_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
    let mut events = vec![event];
    let mut agents = Vec::with_capacity(live.len());
    for previous in live {
        if previous.owner != current.owner {
            return Err(SandboxStoreError::Conflict);
        }
        if matches!(previous.status, AgentStatus::Starting | AgentStatus::Paused) {
            if previous.conversation.active_turn.is_some()
                || previous.conversation.turn_timeout.is_some()
            {
                return Err(SandboxStoreError::Conflict);
            }
            continue;
        }
        let mut agent = previous.clone();
        let mut logs = Vec::with_capacity(2);
        logs.extend(agent.conversation.interrupt_active_turn());
        agent.conversation.turn_timeout = None;
        agent
            .transition(AgentStatus::Paused, at.to_owned(), None)
            .map_err(|_| SandboxStoreError::Conflict)?;
        logs.push(AgentLogKind::StatusChanged {
            from: previous.status,
            to: AgentStatus::Paused,
        });
        agent.conversation.last_seq = agent
            .conversation
            .last_seq
            .checked_add(logs.len() as u64)
            .ok_or(SandboxStoreError::SequenceConflict)?;
        agent.work.settle(at.to_owned());
        agent.work.next_fence = agent
            .work
            .next_fence
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        agent.hydrate_operation_fence(
            previous
                .operation_fence()
                .checked_add(1)
                .ok_or(SandboxStoreError::Conflict)?,
        );
        events.push(SandboxEventKind::AgentStatusChanged {
            agent_id: previous.id.clone(),
            from: previous.status,
            to: AgentStatus::Paused,
        });
        agents.push(SandboxLifecycleAgentMutation {
            expected_revision: previous.revision,
            agent,
            logs,
        });
    }
    Ok(SandboxLifecycleMutation {
        guard: SandboxMutationGuard::capture(current),
        sandbox,
        agents,
        agent_scope: SandboxLifecycleAgentScope::AllLive,
        appended_at: at.to_owned(),
        events,
    })
}
