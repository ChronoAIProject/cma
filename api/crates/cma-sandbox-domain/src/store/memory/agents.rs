use cma_types::{AgentId, SandboxId, SubjectId};

use crate::agent::Agent;
use crate::create_record;
use crate::store::SandboxStoreError;

use super::agent_rules::{
    agent_belongs_to_owner, agent_occupies_worktree, check_fresh_agent, sandbox_agent_row,
};
use super::MemoryState;

impl<Request> MemoryState<Request> {
    /// Preserve the row order so the caller can validate each log before reading the next Agent.
    // formal: blocked — HashMap supplies the stored key and Agent at each step. | sandbox_agent_row_rule
    pub fn sandbox_agent_rows<'a>(
        &'a self,
        sandbox: &'a SandboxId,
    ) -> impl Iterator<Item = Result<(&'a AgentId, &'a Agent), SandboxStoreError>> + 'a {
        self.agents.iter().filter_map(move |(key, agent)| {
            match sandbox_agent_row(
                agent.sandbox_id.as_str(),
                sandbox.as_str(),
                key.as_str(),
                agent.id.as_str(),
            ) {
                Ok(false) => None,
                Ok(true) => Some(Ok((key, agent))),
                Err(message) => Some(Err(SandboxStoreError::Corrupt(message.into()))),
            }
        })
    }

    // formal: blocked — HashMap supplies the existing Worktree occupants and key before insertion. | fresh_agent_rule, agent_worktree_rule, reserved_creation_rule
    pub fn create_agent(&mut self, agent: Agent) -> Result<(), SandboxStoreError> {
        check_fresh_agent(
            agent.work.resolved_skills.is_some(),
            agent.work.live_skills.len(),
            agent.work.worktree_recoveries.len(),
        )?;
        let reserved = self.agents.values().any(|stored| {
            agent_occupies_worktree(
                stored.worktree_id.as_str(),
                agent.worktree_id.as_str(),
                stored.status,
            )
        });
        let id = agent.id.clone();
        create_record!(self, agents, id, agent, reserved)
    }

    // formal: open — Select only the given owner's records and pair each with its exact Agent ID.
    pub fn agent_page_values(&self, owner: &SubjectId) -> Vec<(String, Agent)> {
        self.agents
            .values()
            .filter(|agent| agent_belongs_to_owner(agent.owner.as_str(), owner.as_str()))
            .map(|agent| (agent.id.to_string(), agent.clone()))
            .collect()
    }
}
