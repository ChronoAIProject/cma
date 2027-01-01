use async_trait::async_trait;

use super::*;
use crate::sandbox::store::{AgentReadQueryStore, AgentRetainedOutputCapture};
use crate::sandbox::AgentListQuery;

#[async_trait]
impl AgentReadQueryStore for InMemorySandboxStore {
    async fn retained_agent_output(
        &self,
        agent: &Agent,
    ) -> Result<Option<AgentMessageCheckpoint>, SandboxStoreError> {
        let state = self.lock();
        let current = state
            .domain
            .agents
            .get(&agent.id)
            .ok_or(SandboxStoreError::NotFound)?;
        if current.created_at != agent.created_at || current.owner != agent.owner {
            return Err(SandboxStoreError::NotFound);
        }
        Ok(state.agent_retained_output.get(&agent.id).cloned())
    }

    async fn agent_bound_retained_output(
        &self,
        agent: &Agent,
        binding: &crate::sandbox::agent_io::CommandOutputBinding,
    ) -> Result<Option<AgentRetainedOutputCapture>, SandboxStoreError> {
        let state = self.lock();
        let current = state
            .domain
            .agents
            .get(&agent.id)
            .ok_or(SandboxStoreError::NotFound)?;
        if current.created_at != agent.created_at
            || current.owner != agent.owner
            || current.worktree_id != agent.worktree_id
            || current.workspace_id != agent.workspace_id
            || current.sandbox_id != agent.sandbox_id
            || binding.agent_id != agent.id
        {
            return Err(SandboxStoreError::CommandOutputMismatch);
        }
        let entries = state
            .domain
            .agent_logs
            .get(&agent.id)
            .map_or(&[][..], Vec::as_slice);
        let point = |sequence: u64| {
            usize::try_from(sequence.checked_sub(1)?)
                .ok()
                .and_then(|i| entries.get(i))
                .filter(|entry| entry.seq <= agent.conversation.last_seq)
        };
        let turn = point(binding.turn_sequence);
        binding.verify(point(binding.operation_sequence), turn)?;
        Ok(state
            .agent_retained_output
            .get(&agent.id)
            .cloned()
            .map(|checkpoint| {
                let evidence = turn
                    .into_iter()
                    .cloned()
                    .chain(
                        (checkpoint.after_seq.saturating_add(1)
                            ..=agent
                                .conversation
                                .last_seq
                                .min(checkpoint.after_seq.saturating_add(64)))
                            .filter_map(point)
                            .cloned(),
                    )
                    .collect();
                AgentRetainedOutputCapture {
                    checkpoint,
                    evidence,
                }
            }))
    }

    async fn list_owned_agents(
        &self,
        owner: &SubjectId,
        query: &AgentListQuery,
        request: &PageRequest,
    ) -> Result<Page<Agent>, SandboxStoreError> {
        let values = self
            .lock()
            .domain
            .agents
            .values()
            .filter(|agent| &agent.owner == owner && query.matches(&agent.sandbox_id, &agent.workspace_id, agent.status))
            .map(|agent| (agent.id.to_string(), agent.clone()))
            .collect();
        page(values, request)
    }
}

#[cfg(test)]
impl InMemorySandboxStore {
    pub(crate) fn retain_agent_output_for_test(
        &self,
        id: &AgentId,
        prefix: AgentMessageCheckpoint,
    ) {
        self.lock().agent_retained_output.insert(id.clone(), prefix);
    }

    pub(crate) fn replace_agent_log_for_test(&self, id: &AgentId, entries: Vec<AgentLogEntry>) {
        self.lock().domain.agent_logs.insert(id.clone(), entries);
    }
}

#[cfg(test)]
impl InMemorySandboxStore {
    pub(crate) fn with_agent_fixture(agent: Agent) -> Self {
        agent
            .work
            .validate_resolved_skills(&agent.profile.content.skills)
            .expect("valid stored skill material");
        let store = Self::default();
        store.lock().domain.agents.insert(agent.id.clone(), agent);
        store
    }
}
