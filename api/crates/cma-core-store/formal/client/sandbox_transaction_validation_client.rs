use cma_core_store::sandbox_transaction_validation::rules::{
    initial_worktree_agent_matches, workspace_event_matches, FailureFields, InitialAgent,
    InitialWorktree, WorkspaceEvent, WorkspaceFields,
};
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
}
