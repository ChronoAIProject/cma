//! Validate a proposed Worktree delta in the same Agent publication.

use crate::status::WorktreeStatus;
use crate::store::SandboxStoreError;
use crate::workspace_commit::valid_workspace_commit;
use crate::worktree::Worktree;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_worktree_validation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublicationKind {
    Intent,
    StartupNotice,
    Retry,
    WorkspaceBound,
    Advance,
    StartupFailure,
    Stop,
    Delete,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone)]
pub struct VersionedWorktree {
    pub expected_revision: u64,
    pub worktree: Worktree,
}

/// Check the required successor and its exact retained identity before publication.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worktree_publication_delta_rule(current, offered, kind, result)))]
pub fn validate_worktree_delta(
    current: &Worktree,
    offered: Option<&VersionedWorktree>,
    kind: PublicationKind,
) -> Result<(), SandboxStoreError> {
    let (delta, status) = match (kind, current.status, offered) {
        (PublicationKind::WorkspaceBound, WorktreeStatus::Creating, Some(delta))
            if current.base_commit.is_empty()
                && valid_workspace_commit(delta.worktree.base_commit.as_str()) =>
        {
            (delta, WorktreeStatus::Creating)
        }
        (PublicationKind::WorkspaceBound, _, _) => return Err(SandboxStoreError::Conflict),
        (PublicationKind::StartupFailure, WorktreeStatus::Creating, Some(delta)) => {
            (delta, WorktreeStatus::Failed)
        }
        (PublicationKind::StartupFailure, WorktreeStatus::Creating, None) => {
            return Err(SandboxStoreError::Conflict);
        }
        (_, _, None) => return Ok(()),
        _ => return Err(SandboxStoreError::Conflict),
    };
    let next = &delta.worktree;
    let same_agent = match (&current.agent_id, &next.agent_id) {
        (Some(previous), Some(proposed)) => previous.as_str() == proposed.as_str(),
        (None, None) => true,
        _ => false,
    };
    if delta.expected_revision != current.revision
        || next.revision != current.revision.checked_add(1).unwrap_or(0)
        || next.status as u8 != status as u8
        || next.id.as_str() != current.id.as_str()
        || next.workspace_id.as_str() != current.workspace_id.as_str()
        || next.sandbox_id.as_str() != current.sandbox_id.as_str()
        || next.owner.as_str() != current.owner.as_str()
        || next.name.as_str() != current.name.as_str()
        || next.path.as_str() != current.path.as_str()
        || next.branch.as_str() != current.branch.as_str()
        || (!matches!(kind, PublicationKind::WorkspaceBound)
            && next.base_commit.as_str() != current.base_commit.as_str())
        || !same_agent
    {
        Err(SandboxStoreError::Conflict)
    } else {
        Ok(())
    }
}
