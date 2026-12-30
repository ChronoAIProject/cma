use cma_types::resource_access::ResourceTarget;

use crate::{agent::Agent, sandbox::Sandbox, workspace::Workspace, worktree::Worktree};

use super::lineage_rules::{
    assigned_agent_matches, lineage_ancestry_matches, lineage_target_matches, orphan_parents_match,
    AgentIdentity, LineageRoot, WorkspaceIdentity, WorktreeIdentity,
};

/// Ancestry captured under one store snapshot, independent of the actor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceLineage<Request> {
    pub sandbox: Sandbox<Request>,
    pub workspace: Option<Workspace>,
    pub worktree: Option<Worktree>,
    pub agent: Option<Agent>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CorruptLineage;

impl<Request> ResourceLineage<Request> {
    /// Validate the retained children for inventory when their exact Sandbox is absent.
    // formal: open — The orphan parent comparison is proved by orphan_parents_match; Agent::validate_conversation still checks retained conversation custody.
    pub fn validate_agent_parent_records(
        agent: &Agent,
        workspace: &Workspace,
        worktree: &Worktree,
    ) -> Result<(), CorruptLineage> {
        if !orphan_parents_match(agent.into(), workspace.into(), worktree.into()) {
            return Err(CorruptLineage);
        }
        agent.validate_conversation().map_err(|_| CorruptLineage)
    }

    /// Verify the assigned Agent without widening the Worktree target to an Agent.
    // formal: open — The assigned record comparison is proved by assigned_agent_matches; Agent::validate_conversation still checks retained conversation custody.
    pub fn validate_worktree_agent(&self, agent: &Agent) -> Result<(), CorruptLineage> {
        if !assigned_agent_matches(
            self.sandbox.id.as_str(),
            self.sandbox.owner.as_str(),
            self.workspace.as_ref().map(Into::into),
            self.worktree.as_ref().map(Into::into),
            agent.into(),
        ) {
            return Err(CorruptLineage);
        }
        agent.validate_conversation().map_err(|_| CorruptLineage)
    }

    // formal: open — ancestry and target admission use lineage_ancestry_matches and lineage_target_matches; assigned Agent conversation validation remains open.
    pub fn validate(&self, target: &ResourceTarget) -> Result<(), CorruptLineage> {
        if !lineage_ancestry_matches(
            LineageRoot {
                id: self.sandbox.id.as_str(),
                owner: self.sandbox.owner.as_str(),
                revision: self.sandbox.revision,
            },
            self.workspace.as_ref().map(Into::into),
            self.worktree.as_ref().map(Into::into),
        ) {
            return Err(CorruptLineage);
        }
        if let Some(agent) = &self.agent {
            self.validate_worktree_agent(agent)?;
        }
        if !lineage_target_matches(
            target,
            self.sandbox.id.as_str(),
            self.workspace.as_ref().map(|record| record.id.as_str()),
            self.worktree.as_ref().map(|record| record.id.as_str()),
            self.agent.as_ref().map(|record| record.id.as_str()),
        ) {
            return Err(CorruptLineage);
        }
        Ok(())
    }
}

impl<'a> From<&'a Workspace> for WorkspaceIdentity<'a> {
    // formal: no decision — Borrow the stored identity and carry the exact revision.
    fn from(record: &'a Workspace) -> Self {
        Self {
            id: record.id.as_str(),
            owner: record.owner.as_str(),
            sandbox_id: record.sandbox_id.as_str(),
            revision: record.revision,
        }
    }
}

impl<'a> From<&'a Worktree> for WorktreeIdentity<'a> {
    // formal: no decision — Borrow the stored lineage and assigned Agent identity.
    fn from(record: &'a Worktree) -> Self {
        Self {
            id: record.id.as_str(),
            owner: record.owner.as_str(),
            sandbox_id: record.sandbox_id.as_str(),
            workspace_id: record.workspace_id.as_str(),
            assigned_agent: record.agent_id.as_ref().map(|id| id.as_str()),
            revision: record.revision,
        }
    }
}

impl<'a> From<&'a Agent> for AgentIdentity<'a> {
    // formal: no decision — Borrow the stored Agent and parent identities.
    fn from(record: &'a Agent) -> Self {
        Self {
            id: record.id.as_str(),
            owner: record.owner.as_str(),
            sandbox_id: record.sandbox_id.as_str(),
            workspace_id: record.workspace_id.as_str(),
            worktree_id: record.worktree_id.as_str(),
            revision: record.revision,
        }
    }
}
