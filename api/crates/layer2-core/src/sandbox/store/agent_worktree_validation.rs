use crate::sandbox::{Worktree, WorktreeStatus};

use super::agent_work_transition_validation::PublicationKind;
use super::{AgentWorkMutation, SandboxStoreError, VersionedWorktree};

pub(super) fn validate_worktree_delta(
    current: &Worktree,
    mutation: &AgentWorkMutation,
    kind: PublicationKind,
) -> Result<(), SandboxStoreError> {
    if kind == PublicationKind::WorkspaceBound {
        let versioned = mutation
            .worktree
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?;
        let commit = &versioned.worktree.base_commit;
        if current.status != WorktreeStatus::Creating
            || !current.base_commit.is_empty()
            || !matches!(commit.len(), 40 | 64)
            || !commit.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(SandboxStoreError::Conflict);
        }
        let mut original = current.clone();
        original.base_commit.clone_from(commit);
        return validate_versioned_worktree(&original, versioned, WorktreeStatus::Creating);
    }
    match (kind, current.status, mutation.worktree.as_ref()) {
        (PublicationKind::StartupFailure, WorktreeStatus::Creating, Some(versioned)) => {
            validate_versioned_worktree(current, versioned, WorktreeStatus::Failed)
        }
        (PublicationKind::StartupFailure, WorktreeStatus::Creating, None) => {
            Err(SandboxStoreError::Conflict)
        }
        (_, _, None) => Ok(()),
        _ => Err(SandboxStoreError::Conflict),
    }
}

fn validate_versioned_worktree(
    current: &Worktree,
    versioned: &VersionedWorktree,
    expected_status: WorktreeStatus,
) -> Result<(), SandboxStoreError> {
    let next = &versioned.worktree;
    if versioned.expected_revision != current.revision
        || next.revision != current.revision.checked_add(1).unwrap_or(0)
        || next.status != expected_status
        || next.id != current.id
        || next.workspace_id != current.workspace_id
        || next.sandbox_id != current.sandbox_id
        || next.owner != current.owner
        || next.name != current.name
        || next.path != current.path
        || next.branch != current.branch
        || next.base_commit != current.base_commit
        || next.agent_id != current.agent_id
    {
        Err(SandboxStoreError::Conflict)
    } else {
        Ok(())
    }
}
