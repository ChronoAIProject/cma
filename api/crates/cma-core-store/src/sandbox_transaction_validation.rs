//! Validate the Sandbox transaction's aggregate lineage and event.

use layer2_core::sandbox::store::{SandboxStoreError, SandboxTransaction};
use layer2_core::sandbox::{SandboxEventKind, WorkspaceStatus};

// formal: blocked — Compare the original worktree/Agent lineage and Workspace event fields. | Sandbox transaction and domain records | workspace_admission_and_terminal_event_failures_roll_back_the_aggregate
pub fn validate_transaction(transaction: &SandboxTransaction) -> Result<(), SandboxStoreError> {
    match transaction {
        SandboxTransaction::CreateWorktreeAndAgent {
            worktree, agent, ..
        } if worktree.revision != 1
            || agent.revision != 1
            || agent.conversation.last_seq != 0
            || agent.worktree_id != worktree.id
            || agent.workspace_id != worktree.workspace_id
            || agent.sandbox_id != worktree.sandbox_id
            || agent.owner != worktree.owner
            || worktree.agent_id.as_ref() != Some(&agent.id) =>
        {
            Err(SandboxStoreError::InvalidTransaction(
                "worktree and agent lineage or initial revisions disagree",
            ))
        }
        SandboxTransaction::SaveWorkspaceAndAppend {
            workspace, event, ..
        } if !workspace_event_matches(workspace, event) => Err(
            SandboxStoreError::InvalidTransaction("workspace state and event disagree"),
        ),
        _ => Ok(()),
    }
}

// formal: blocked — Compare the Workspace status and the exact event payload. | Workspace and Sandbox event records | workspace_admission_and_terminal_event_failures_roll_back_the_aggregate
fn workspace_event_matches(
    workspace: &layer2_core::sandbox::Workspace,
    event: &SandboxEventKind,
) -> bool {
    match event {
        SandboxEventKind::WorkspaceReady {
            workspace_id,
            resolved_commit,
        } => {
            workspace.status == WorkspaceStatus::Ready
                && workspace_id == &workspace.id
                && workspace.resolved_commit.as_ref() == Some(resolved_commit)
        }
        SandboxEventKind::WorkspaceFailed {
            workspace_id,
            failure,
        } => {
            workspace.status == WorkspaceStatus::Failed
                && workspace_id == &workspace.id
                && workspace.failed.as_ref() == Some(failure)
        }
        SandboxEventKind::WorkspaceRemoved { workspace_id } => {
            workspace.status == WorkspaceStatus::Removed && workspace_id == &workspace.id
        }
        _ => false,
    }
}
