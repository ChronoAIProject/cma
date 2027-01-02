use super::{hierarchy, AgentStartupClaim, Sandbox, State, Workspace, Worktree, WorktreeStatus};
use cma_operation_runner::fenced_timeout::start_agent_memory::memory_startup_current_agent_matches;
use cma_sandbox_domain::lease::startup_parents::{
    ready_record_equal, startup_parents_match, StartupParentScope, StartupParents,
};
use cma_sandbox_domain::runtime_binding::same_runtime_binding;

// formal: no decision — Read the hydrated Agent and original checkout for cma_operation_runner::fenced_timeout::start_agent_memory::memory_startup_current_agent_matches and the shared parent comparison.
pub(in crate::sandbox::store::memory) fn current_hierarchy(
    state: &State,
    claim: &AgentStartupClaim,
) -> bool {
    let current = state
        .agents
        .get(&claim.agent.id)
        .cloned()
        .map(|mut current| {
            current.hydrate_operation_lease(Some(claim.lease.clone()));
            current
        });
    memory_startup_current_agent_matches(
        &claim.agent,
        current.as_ref(),
        claim.sandbox_fence,
        claim.workspace_fence,
        PartialEq::eq,
    ) && same_checkout(
        hierarchy(state, &claim.agent, WorktreeStatus::Creating),
        claim,
        &claim.worktree,
    )
}

// formal: no decision — Compare the locked parents and Worktree through cma_sandbox_domain::lease::startup_parents::startup_parents_match and ready_record_equal.
pub(super) fn same_checkout(
    observed: Option<(&Sandbox, &Workspace, &Worktree)>,
    claim: &AgentStartupClaim,
    expected_worktree: &Worktree,
) -> bool {
    observed.is_some_and(|(sandbox, workspace, worktree)| {
        same_parents(sandbox, workspace, claim)
            && ready_record_equal(Some(expected_worktree), Some(worktree), PartialEq::eq)
    })
}

// formal: no decision — Borrow the actual parent records for cma_sandbox_domain::lease::startup_parents::startup_parents_match.
fn same_parents(sandbox: &Sandbox, workspace: &Workspace, claim: &AgentStartupClaim) -> bool {
    startup_parents_match(
        startup_parent_snapshot(sandbox, workspace),
        startup_parent_snapshot(&claim.sandbox, &claim.workspace),
        StartupParentScope::Checkout,
        same_runtime_binding,
        PartialEq::eq,
    )
}

// formal: no decision — Borrow the parent fields from the memory snapshot.
fn startup_parent_snapshot<'a>(
    sandbox: &'a Sandbox,
    workspace: &'a Workspace,
) -> StartupParents<'a, &'a crate::sandbox::RuntimeBinding, &'a crate::sandbox::SandboxHome> {
    StartupParents {
        sandbox: sandbox.id.as_str(),
        sandbox_created_at: &sandbox.created_at,
        runtime: sandbox.runtime.as_ref(),
        home: sandbox.lifecycle.home.as_deref(),
        generation_high_water: sandbox.lifecycle.runtime_generation_high_water,
        workspace: workspace.id.as_str(),
        workspace_name: &workspace.name,
        workspace_created_at: &workspace.created_at,
        sandbox_fence: None,
        workspace_fence: None,
        commit: workspace.resolved_commit.as_deref(),
    }
}

#[cfg(test)]
mod tests {
    use super::same_parents;
    use crate::sandbox::store::AgentStartupClaim;
    use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};

    fn matched() -> (
        crate::sandbox::Sandbox,
        crate::sandbox::Workspace,
        AgentStartupClaim,
    ) {
        let mut sandbox = crate::sandbox::tests::sandbox();
        sandbox.runtime = Some(crate::sandbox::RuntimeBinding {
            boot_id: Some("b".repeat(32)),
            runtime_id: "fixture-runtime".into(),
            runtime_version: "fixture-image".into(),
            provision_generation: Some(1),
            bound_at: "2026-09-05T00:00:00Z".into(),
        });
        sandbox.lifecycle.runtime_generation_high_water = 3;
        let workspace = crate::sandbox::tests::workspace();
        let claim = AgentStartupClaim {
            lease: ActiveOpLease::successor(
                None,
                "parent-start".into(),
                MajorOpKind::StartAgent,
                "member".into(),
                1_000,
            )
            .unwrap(),
            receiver_epoch: None,
            agent: crate::sandbox::tests::agent(),
            sandbox: sandbox.clone(),
            sandbox_fence: None,
            workspace: workspace.clone(),
            workspace_fence: None,
            worktree: crate::sandbox::tests::worktree(),
            first_command: None,
            first_command_hold: None,
            startup_open_payload: None,
        };
        (sandbox, workspace, claim)
    }

    #[test]
    fn same_parents_requires_the_same_sandbox_workspace_and_runtime() {
        let (sandbox, workspace, claim) = matched();
        assert!(same_parents(&sandbox, &workspace, &claim));

        let mut other_sandbox = claim.clone();
        other_sandbox.sandbox.id = crate::SandboxId("other-sandbox".into());
        assert!(!same_parents(&sandbox, &workspace, &other_sandbox));

        let mut other_name = claim.clone();
        other_name.workspace.name = "other-project".into();
        assert!(!same_parents(&sandbox, &workspace, &other_name));

        let mut other_boot = claim.clone();
        other_boot.sandbox.runtime.as_mut().unwrap().boot_id = Some("c".repeat(32));
        assert!(!same_parents(&sandbox, &workspace, &other_boot));
    }
}
