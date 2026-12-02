use super::super::super::lifecycle_agent_validation::prepare_paused_agent;
use super::{Sandbox, SandboxEventKind, SandboxStoreError, State};
use crate::sandbox::store::{
    SandboxLifecycleAgentScope, SandboxLifecycleMutation, SandboxMutationGuard,
    MAX_SANDBOX_LIFECYCLE_AGENTS,
};
use crate::sandbox::AgentStatus;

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
        let mutation = prepare_paused_agent(previous, at)?;
        events.push(SandboxEventKind::AgentStatusChanged {
            agent_id: previous.id.clone(),
            from: previous.status,
            to: AgentStatus::Paused,
        });
        agents.push(mutation);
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
