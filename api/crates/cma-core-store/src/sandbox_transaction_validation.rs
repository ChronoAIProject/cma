//! Validate the Sandbox transaction's aggregate lineage and event.

use layer2_core::sandbox::store::{SandboxStoreError, SandboxTransaction};
use layer2_core::sandbox::{SandboxEventKind, TypedFailure};

pub mod rules;

use rules::{
    initial_worktree_agent_matches, workspace_event_matches, FailureFields, InitialAgent,
    InitialWorktree, WorkspaceEvent, WorkspaceFields,
};

// formal: core — Project the required transaction fields and map each rule's refusal to its exact domain error. | layer2_core transaction and aggregate types | Preserve exact lineage and event decisions. | sandbox_transaction_validation::rules::workspace_event_matches
pub fn validate_transaction(transaction: &SandboxTransaction) -> Result<(), SandboxStoreError> {
    match transaction {
        SandboxTransaction::CreateWorktreeAndAgent {
            worktree, agent, ..
        } => {
            let worktree = InitialWorktree {
                revision: worktree.revision,
                id: worktree.id.as_str(),
                workspace: worktree.workspace_id.as_str(),
                sandbox: worktree.sandbox_id.as_str(),
                owner: worktree.owner.as_str(),
                attached_agent: worktree.agent_id.as_ref().map(|id| id.as_str()),
            };
            let agent = InitialAgent {
                revision: agent.revision,
                last_seq: agent.conversation.last_seq,
                id: agent.id.as_str(),
                worktree: agent.worktree_id.as_str(),
                workspace: agent.workspace_id.as_str(),
                sandbox: agent.sandbox_id.as_str(),
                owner: agent.owner.as_str(),
            };
            if !initial_worktree_agent_matches(&worktree, &agent) {
                return Err(SandboxStoreError::InvalidTransaction(
                    "worktree and agent lineage or initial revisions disagree",
                ));
            }
        }
        SandboxTransaction::SaveWorkspaceAndAppend {
            workspace, event, ..
        } => {
            let workspace = WorkspaceFields {
                id: workspace.id.as_str(),
                status: workspace.status.as_str(),
                commit: workspace.resolved_commit.as_deref(),
                failure: workspace.failed.as_ref().map(failure_fields),
            };
            let event = match event {
                SandboxEventKind::WorkspaceReady {
                    workspace_id,
                    resolved_commit,
                } => WorkspaceEvent::Ready {
                    id: workspace_id.as_str(),
                    commit: resolved_commit,
                },
                SandboxEventKind::WorkspaceFailed {
                    workspace_id,
                    failure,
                } => WorkspaceEvent::Failed {
                    id: workspace_id.as_str(),
                    failure: failure_fields(failure),
                },
                SandboxEventKind::WorkspaceRemoved { workspace_id } => WorkspaceEvent::Removed {
                    id: workspace_id.as_str(),
                },
                _ => WorkspaceEvent::Other,
            };
            if !workspace_event_matches(&workspace, &event) {
                return Err(SandboxStoreError::InvalidTransaction(
                    "workspace state and event disagree",
                ));
            }
        }
        _ => {}
    }
    Ok(())
}

// formal: no decision — Borrow both existing failure fields.
fn failure_fields(failure: &TypedFailure) -> FailureFields<'_> {
    FailureFields {
        class: &failure.class,
        detail: &failure.detail,
    }
}
