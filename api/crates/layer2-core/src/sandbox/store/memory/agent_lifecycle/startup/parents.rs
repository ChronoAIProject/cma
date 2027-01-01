use super::*;

pub(in crate::sandbox::store::memory) fn current_hierarchy(
    state: &State,
    claim: &AgentStartupClaim,
) -> bool {
    state.domain.agents.get(&claim.agent.id).is_some_and(|current| {
        let mut current = current.clone();
        current.hydrate_operation_lease(Some(claim.lease.clone()));
        current == claim.agent
    }) && claim.sandbox_fence.is_none()
        && claim.workspace_fence.is_none()
        && hierarchy(state, &claim.agent, WorktreeStatus::Creating).is_some_and(
            |(sandbox, workspace, worktree)| {
                same_parents(sandbox, workspace, claim) && worktree == &claim.worktree
            },
        )
}

pub(super) fn same_parents(
    sandbox: &Sandbox,
    workspace: &Workspace,
    claim: &AgentStartupClaim,
) -> bool {
    sandbox.id == claim.sandbox.id
        && sandbox.created_at == claim.sandbox.created_at
        && sandbox.runtime.is_some()
        && sandbox.runtime == claim.sandbox.runtime
        && sandbox.lifecycle.home == claim.sandbox.lifecycle.home
        && sandbox.lifecycle.runtime_generation_high_water
            == claim.sandbox.lifecycle.runtime_generation_high_water
        && workspace.id == claim.workspace.id
        && workspace.name == claim.workspace.name
        && workspace.created_at == claim.workspace.created_at
        && workspace.resolved_commit == claim.workspace.resolved_commit
}
