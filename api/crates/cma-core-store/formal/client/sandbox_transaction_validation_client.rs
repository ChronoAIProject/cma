use cma_core_store::sandbox_transaction_validation::rules::{
    initial_worktree_agent_matches, workspace_event_matches, FailureFields, InitialAgent,
    InitialWorktree, WorkspaceEvent, WorkspaceFields, workspace_ready_parent,
    workspace_ready_transition, ReadyParent, ReadyWorkspace, ReadyWrite,
};
use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus};
use vstd::prelude::*;

verus! {
    pub fn linked_initial_lineage(worktree: &InitialWorktree<'_>, agent: &InitialAgent<'_>) {
        let result = initial_worktree_agent_matches(worktree, agent);
        let worktree = InitialWorktree {
            revision: 1, id: "wt", workspace: "ws", sandbox: "sb",
            owner: "owner", attached_agent: Some("agent"),
        };
        let valid_agent = InitialAgent {
            revision: 1, last_seq: 0, id: "agent", worktree: "wt",
            workspace: "ws", sandbox: "sb", owner: "owner",
        };
        let other_owner = InitialAgent { owner: "other", ..valid_agent };
        let valid = initial_worktree_agent_matches(&worktree, &valid_agent);
        let denied = initial_worktree_agent_matches(&worktree, &other_owner);
        assert(valid && !denied // checks initial_worktree_agent_rule with sandbox_transaction_validation_client::linked_initial_lineage in sandbox_transaction_validation::initial_lineage_rejects_a_foreign_owner
            && (result ==> agent.revision == 1 && agent.last_seq == 0));
    }

    pub fn linked_workspace_event(workspace: &WorkspaceFields<'_>, event: &WorkspaceEvent<'_>) {
        let _ = workspace_event_matches(workspace, event);
        let ready = WorkspaceFields {
            id: "workspace", status: "ready", commit: Some("commit-a"), failure: None,
        };
        let matching = workspace_event_matches(&ready, &WorkspaceEvent::Ready {
            id: "workspace", commit: "commit-a",
        });
        let different_commit = workspace_event_matches(&ready, &WorkspaceEvent::Ready {
            id: "workspace", commit: "commit-b",
        });
        let other_event = workspace_event_matches(&ready, &WorkspaceEvent::Other);
        let failed = WorkspaceFields {
            id: "workspace", status: "failed", commit: None,
            failure: Some(FailureFields { class: "failure", detail: "detail" }),
        };
        let exact_failure = workspace_event_matches(&failed, &WorkspaceEvent::Failed {
            id: "workspace", failure: FailureFields { class: "failure", detail: "detail" },
        });
        let different_detail = workspace_event_matches(&failed, &WorkspaceEvent::Failed {
            id: "workspace", failure: FailureFields { class: "failure", detail: "other" },
        });
        assert(matching && !different_commit && !other_event && exact_failure && !different_detail); // checks workspace_event_rule with sandbox_transaction_validation_client::linked_workspace_event in sandbox_transaction_validation::terminal_events_require_the_exact_commit_and_failure
    }

    pub fn linked_workspace_ready_transition(current: &ReadyWorkspace<'_>, next: &ReadyWorkspace<'_>) {
        let decision = workspace_ready_transition(current, next);
        let prepared = ReadyWorkspace { status: WorkspaceStatus::Preparing, owner: "owner-a", sandbox_id: "sbx-a" };
        let ready = ReadyWorkspace { status: WorkspaceStatus::Ready, owner: "owner-a", sandbox_id: "sbx-a" };
        let wrong = ReadyWorkspace { status: WorkspaceStatus::Ready, owner: "owner-a", sandbox_id: "sbx-b" };
        let admitted = workspace_ready_transition(&prepared, &ready);
        let refused = workspace_ready_transition(&prepared, &wrong);
        let skipped = workspace_ready_transition(&ready, &prepared);
        let ghost exact = (decision is Skip) == (!(next.status is Ready))
            && (decision matches ReadyWrite::ReadParent { sandbox_id } ==> sandbox_id@ == current.sandbox_id@)
            && (admitted matches ReadyWrite::ReadParent { sandbox_id } && sandbox_id@ == "sbx-a"@)
            && refused is Refuse && skipped is Skip;
        assert(exact); // checks workspace_ready_transition_rule with sandbox_transaction_validation_client::linked_workspace_ready_transition in sandbox_transaction_validation::ready_transition_requires_the_prepared_workspace_parent
    }

    pub fn linked_workspace_ready_parent(owner: &str, observed: &str, status: SandboxStatus) {
        let decision = workspace_ready_parent(owner, observed, status);
        let active = workspace_ready_parent(owner, owner, SandboxStatus::Active);
        let bootstrap = workspace_ready_parent(owner, owner, SandboxStatus::Provisioning);
        let foreign = workspace_ready_parent("owner-a", "owner-b", SandboxStatus::Active);
        let ghost exact = (decision is Refuse) == (owner@ != observed@)
            && (decision is Active) == (owner@ == observed@ && status is Active)
            && active is Active && bootstrap is CheckBootstrap && foreign is Refuse;
        assert(exact); // checks workspace_ready_parent_rule with sandbox_transaction_validation_client::linked_workspace_ready_parent in sandbox_transaction_validation::ready_parent_requires_the_owner_before_checking_bootstrap
    }
}
