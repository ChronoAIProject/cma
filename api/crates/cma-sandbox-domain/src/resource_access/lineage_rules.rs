use cma_types::nonblank;
use cma_types::resource_access::ResourceTarget;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lineage_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Copy, Clone)]
pub struct LineageRoot<'a> {
    pub id: &'a str,
    pub owner: &'a str,
    pub revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Copy, Clone)]
pub struct WorkspaceIdentity<'a> {
    pub id: &'a str,
    pub owner: &'a str,
    pub sandbox_id: &'a str,
    pub revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Copy, Clone)]
pub struct WorktreeIdentity<'a> {
    pub id: &'a str,
    pub owner: &'a str,
    pub sandbox_id: &'a str,
    pub workspace_id: &'a str,
    pub assigned_agent: Option<&'a str>,
    pub revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Copy, Clone)]
pub struct AgentIdentity<'a> {
    pub id: &'a str,
    pub owner: &'a str,
    pub sandbox_id: &'a str,
    pub workspace_id: &'a str,
    pub worktree_id: &'a str,
    pub revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lineage_ancestry_rule(root, workspace, worktree, result)))]
pub fn lineage_ancestry_matches(
    root: LineageRoot<'_>,
    workspace: Option<WorkspaceIdentity<'_>>,
    worktree: Option<WorktreeIdentity<'_>>,
) -> bool {
    if !nonblank(root.id) || !nonblank(root.owner) || root.revision == 0 {
        return false;
    }
    if let Some(record) = workspace {
        if record.owner != root.owner || record.sandbox_id != root.id || record.revision == 0 {
            return false;
        }
    }
    if let Some(tree) = worktree {
        let Some(parent) = workspace else {
            return false;
        };
        return tree.owner == root.owner
            && tree.workspace_id == parent.id
            && tree.sandbox_id == root.id
            && tree.revision != 0;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures assigned_agent_rule(sandbox_id, owner, workspace, worktree, agent, result)))]
pub fn assigned_agent_matches(
    sandbox_id: &str,
    owner: &str,
    workspace: Option<WorkspaceIdentity<'_>>,
    worktree: Option<WorktreeIdentity<'_>>,
    agent: AgentIdentity<'_>,
) -> bool {
    let (Some(workspace), Some(worktree)) = (workspace, worktree) else {
        return false;
    };
    matches!(worktree.assigned_agent, Some(id) if id == agent.id)
        && agent.owner == owner
        && agent.sandbox_id == sandbox_id
        && agent.workspace_id == workspace.id
        && agent.worktree_id == worktree.id
        && agent.revision != 0
}

// Rule — A target without a stored Agent needs no assignment. A stored Agent must be the assigned one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_agent_rule(sandbox_id, owner, workspace, worktree, agent, result)))]
pub fn stored_agent_matches(
    sandbox_id: &str,
    owner: &str,
    workspace: Option<WorkspaceIdentity<'_>>,
    worktree: Option<WorktreeIdentity<'_>>,
    agent: Option<AgentIdentity<'_>>,
) -> bool {
    match agent {
        Some(agent) => assigned_agent_matches(sandbox_id, owner, workspace, worktree, agent),
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures orphan_parents_rule(agent, workspace, worktree, result)))]
pub fn orphan_parents_match(
    agent: AgentIdentity<'_>,
    workspace: WorkspaceIdentity<'_>,
    worktree: WorktreeIdentity<'_>,
) -> bool {
    assigned_agent_matches(
        agent.sandbox_id,
        agent.owner,
        Some(workspace),
        Some(worktree),
        agent,
    ) && workspace.owner == agent.owner
        && worktree.owner == agent.owner
        && workspace.sandbox_id == agent.sandbox_id
        && worktree.sandbox_id == agent.sandbox_id
        && worktree.workspace_id == workspace.id
        && nonblank(agent.owner)
        && nonblank(agent.sandbox_id)
        && worktree.revision != 0
        && workspace.revision != 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lineage_target_rule(target, sandbox, workspace, worktree, agent, result)))]
pub fn lineage_target_matches(
    target: &ResourceTarget,
    sandbox: &str,
    workspace: Option<&str>,
    worktree: Option<&str>,
    agent: Option<&str>,
) -> bool {
    match target {
        ResourceTarget::Sandbox { sandbox_id } => {
            sandbox == sandbox_id.as_str()
                && workspace.is_none()
                && worktree.is_none()
                && agent.is_none()
        }
        ResourceTarget::Workspace { workspace_id } => {
            matches!(workspace, Some(id) if id == workspace_id.as_str())
                && worktree.is_none()
                && agent.is_none()
        }
        ResourceTarget::Worktree { worktree_id } => {
            matches!(worktree, Some(id) if id == worktree_id.as_str()) && agent.is_none()
        }
        ResourceTarget::Agent { agent_id } => matches!(agent, Some(id) if id == agent_id.as_str()),
    }
}
