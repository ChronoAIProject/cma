use cma_types::resource_access::has_non_whitespace;

verus! {

pub open spec fn lineage_ancestry_rule(
    root: LineageRoot<'_>, workspace: Option<WorkspaceIdentity<'_>>,
    worktree: Option<WorktreeIdentity<'_>>, accepted: bool,
) -> bool {
    let root_valid = root.revision > 0 && has_non_whitespace(root.id@)
        && has_non_whitespace(root.owner@);
    let workspace_valid = workspace is Some ==> {
        let record = workspace->0;
        record.revision > 0 && (record.owner@, record.sandbox_id@) == (root.owner@, root.id@)
    };
    let tree_valid = worktree is Some ==> {
        let tree = worktree->0;
        workspace is Some && tree.revision > 0
            && (tree.owner@, tree.sandbox_id@, tree.workspace_id@)
                == (root.owner@, root.id@, (workspace->0).id@)
    };
    accepted == (root_valid && workspace_valid && tree_valid)
}

pub open spec fn assigned_agent_rule(
    sandbox: &str, owner: &str, workspace: Option<WorkspaceIdentity<'_>>,
    worktree: Option<WorktreeIdentity<'_>>, agent: AgentIdentity<'_>, accepted: bool,
) -> bool {
    accepted == (workspace is Some && worktree is Some && agent.revision > 0
        && (agent.owner@, agent.sandbox_id@, agent.workspace_id@, agent.worktree_id@)
            == (owner@, sandbox@, (workspace->0).id@, (worktree->0).id@)
        && option_text((worktree->0).assigned_agent) == Some(agent.id@))
}

pub open spec fn stored_agent_rule(
    sandbox: &str, owner: &str, workspace: Option<WorkspaceIdentity<'_>>,
    worktree: Option<WorktreeIdentity<'_>>, agent: Option<AgentIdentity<'_>>, accepted: bool,
) -> bool {
    match agent {
        Some(agent) => assigned_agent_rule(sandbox, owner, workspace, worktree, agent, accepted),
        None => accepted,
    }
}

pub open spec fn orphan_parents_rule(
    agent: AgentIdentity<'_>, workspace: WorkspaceIdentity<'_>,
    worktree: WorktreeIdentity<'_>, accepted: bool,
) -> bool {
    let ownership = (workspace.owner@, worktree.owner@) == (agent.owner@, agent.owner@);
    let ancestry = (workspace.sandbox_id@, worktree.sandbox_id@) == (agent.sandbox_id@, agent.sandbox_id@)
        && worktree.workspace_id@ == workspace.id@
        && (agent.workspace_id@, agent.worktree_id@) == (workspace.id@, worktree.id@);
    let revisions = workspace.revision > 0 && worktree.revision > 0 && agent.revision > 0;
    let present = has_non_whitespace(agent.owner@) && has_non_whitespace(agent.sandbox_id@);
    accepted == (ownership && ancestry && revisions && present
        && option_text(worktree.assigned_agent) == Some(agent.id@))
}

pub open spec fn lineage_target_rule(
    target: &ResourceTarget, sandbox: &str, workspace: Option<&str>,
    worktree: Option<&str>, agent: Option<&str>, accepted: bool,
) -> bool {
    let available = (
        Some(sandbox@), option_text(workspace), option_text(worktree), option_text(agent),
    );
    accepted == match target {
        ResourceTarget::Sandbox { sandbox_id } =>
            available == (Some(sandbox_id.0@), None, None, None),
        ResourceTarget::Workspace { workspace_id } =>
            (available.1, available.2, available.3) == (Some(workspace_id.0@), None, None),
        ResourceTarget::Worktree { worktree_id } =>
            (available.2, available.3) == (Some(worktree_id.0@), None),
        ResourceTarget::Agent { agent_id } => available.3 == Some(agent_id.0@),
    }
}

pub open spec fn option_text(value: Option<&str>) -> Option<Seq<char>> {
    match value {
        Some(text) => Some(text@),
        None => None,
    }
}

}
