use cma_types::SubjectId;

use crate::agent::Agent;
use crate::create_record;
use crate::store::SandboxStoreError;

use super::agent_rules::{agent_belongs_to_owner, agent_occupies_worktree, check_fresh_agent};
use super::MemoryState;

impl<Request> MemoryState<Request> {
    // formal: open — Check empty admission evidence before live Worktree uniqueness and the revision guard.
    pub fn create_agent(&mut self, agent: Agent) -> Result<(), SandboxStoreError> {
        check_fresh_agent(
            agent.work.resolved_skills.is_some(),
            agent.work.live_skills.len(),
            agent.work.worktree_recoveries.len(),
        )?;
        if self.agents.values().any(|stored| {
            agent_occupies_worktree(
                stored.worktree_id.as_str(),
                agent.worktree_id.as_str(),
                stored.status,
            )
        }) {
            return Err(SandboxStoreError::Duplicate);
        }
        let id = agent.id.clone();
        create_record!(self, agents, id, agent)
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
