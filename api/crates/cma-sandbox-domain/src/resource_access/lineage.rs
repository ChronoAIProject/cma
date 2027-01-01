use cma_types::resource_access::ResourceTarget;

use crate::{agent::Agent, sandbox::Sandbox, workspace::Workspace, worktree::Worktree};

use super::lineage_rules::{
    lineage_ancestry_matches, lineage_target_matches, orphan_parents_match, stored_agent_matches,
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

// formal: no decision — Check the stored conversation and give its refusal the one name of this check.
fn check_conversation(agent: &Agent) -> Result<(), CorruptLineage> {
    agent.validate_conversation().map_err(|_| CorruptLineage)
}

// formal: core — Pass the stored identities of an Agent and its parents. | resource_access::lineage_rules::orphan_parents_match
fn check_orphan_parents(
    agent: &Agent,
    workspace: &Workspace,
    worktree: &Worktree,
) -> Result<(), CorruptLineage> {
    orphan_parents_match(agent.into(), workspace.into(), worktree.into())
        .then_some(())
        .ok_or(CorruptLineage)
}

impl<Request> ResourceLineage<Request> {
    /// Validate the retained children for inventory when their exact Sandbox is absent.
    // formal: no decision — Check the parents, then the stored conversation.
    pub fn validate_agent_parent_records(
        agent: &Agent,
        workspace: &Workspace,
        worktree: &Worktree,
    ) -> Result<(), CorruptLineage> {
        check_orphan_parents(agent, workspace, worktree)?;
        check_conversation(agent)
    }

    /// Verify the assigned Agent without widening the Worktree target to an Agent.
    // formal: no decision — Check the assignment, then the stored conversation.
    pub fn validate_worktree_agent(&self, agent: &Agent) -> Result<(), CorruptLineage> {
        self.check_assignment(Some(agent))?;
        check_conversation(agent)
    }

    // formal: no decision — Check the ancestry, then the stored Agent and its conversation, then the target.
    pub fn validate(&self, target: &ResourceTarget) -> Result<(), CorruptLineage> {
        self.check_ancestry()?;
        self.check_assignment(self.agent.as_ref())?;
        self.agent.iter().try_for_each(check_conversation)?;
        self.check_target(target)
    }

    // formal: core — Pass the stored identities of the Sandbox, the Workspace and the Worktree. | resource_access::lineage_rules::lineage_ancestry_matches
    fn check_ancestry(&self) -> Result<(), CorruptLineage> {
        let root = LineageRoot {
            id: self.sandbox.id.as_str(),
            owner: self.sandbox.owner.as_str(),
            revision: self.sandbox.revision,
        };
        lineage_ancestry_matches(
            root,
            self.workspace.as_ref().map(Into::into),
            self.worktree.as_ref().map(Into::into),
        )
        .then_some(())
        .ok_or(CorruptLineage)
    }

    // formal: core — Pass the stored identities of the parents and of the Agent, if there is one. | resource_access::lineage_rules::stored_agent_matches
    fn check_assignment(&self, agent: Option<&Agent>) -> Result<(), CorruptLineage> {
        stored_agent_matches(
            self.sandbox.id.as_str(),
            self.sandbox.owner.as_str(),
            self.workspace.as_ref().map(Into::into),
            self.worktree.as_ref().map(Into::into),
            agent.map(Into::into),
        )
        .then_some(())
        .ok_or(CorruptLineage)
    }

    // formal: core — Pass the target and every stored ID. | resource_access::lineage_rules::lineage_target_matches
    fn check_target(&self, target: &ResourceTarget) -> Result<(), CorruptLineage> {
        lineage_target_matches(
            target,
            self.sandbox.id.as_str(),
            self.workspace.as_ref().map(|record| record.id.as_str()),
            self.worktree.as_ref().map(|record| record.id.as_str()),
            self.agent.as_ref().map(|record| record.id.as_str()),
        )
        .then_some(())
        .ok_or(CorruptLineage)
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
