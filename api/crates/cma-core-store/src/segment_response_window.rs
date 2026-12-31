//! Plan authorized bounded legacy response reads from a captured Agent.

use layer2_core::sandbox::Agent;

pub mod rules;

use rules::Lineage;

// formal: no decision — Borrow the lineage identity fields consumed by the binding check.
pub fn lineage(agent: &Agent) -> Lineage<'_> {
    Lineage {
        agent: agent.id.as_str(),
        created_at: agent.created_at.as_str(),
        owner: agent.owner.as_str(),
        workspace: agent.workspace_id.as_str(),
        sandbox: agent.sandbox_id.as_str(),
        worktree: agent.worktree_id.as_str(),
        creation_worktree: agent.creation_worktree_id().as_str(),
    }
}
