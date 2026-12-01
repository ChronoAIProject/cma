use crate::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use crate::sandbox::{Agent, AgentLogKind, AgentStatus, Worktree, WorktreeStatus};

use super::{AgentWorkMutation, SandboxStoreError};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PublicationKind {
    Intent,
    StartupNotice,
    Retry,
    WorkspaceBound,
    Advance,
    Ready,
    StartupFailure,
    Stop,
    Delete,
}

pub(super) fn validate_position(
    agent: &Agent,
    worktree: &Worktree,
) -> Result<(), SandboxStoreError> {
    let lease = agent.operation_lease().ok_or(SandboxStoreError::Conflict)?;
    let positioned = match (agent.status, lease.op_kind) {
        (AgentStatus::Starting, MajorOpKind::StartAgent) => {
            agent.requested_stop_reason.is_none()
                && agent.ready_at.is_none()
                && worktree.status == WorktreeStatus::Creating
        }
        (AgentStatus::Stopping, MajorOpKind::StopAgent) => {
            agent.requested_stop_reason.is_some()
                && matches!(
                    worktree.status,
                    WorktreeStatus::Creating | WorktreeStatus::Ready | WorktreeStatus::Failed
                )
        }
        (AgentStatus::Deleting, MajorOpKind::DeleteAgent) => matches!(
            worktree.status,
            WorktreeStatus::Creating
                | WorktreeStatus::Ready
                | WorktreeStatus::Failed
                | WorktreeStatus::Removing
                | WorktreeStatus::Removed
        ),
        _ => false,
    };
    if positioned
        && lease.phase == OpExecPhase::Executing
        && (agent.status == AgentStatus::Deleting || agent.failure.is_none())
        && agent.deleted_at.is_none()
    {
        Ok(())
    } else {
        Err(SandboxStoreError::Conflict)
    }
}

/// Classify an exact publication by custody and evidence. Terminal runtime
/// effects require their dedicated receipt validators.
pub(super) fn classify_publication(
    current: &Agent,
    tree: &Worktree,
    mutation: &AgentWorkMutation,
    retired_process_absent: bool,
) -> Result<PublicationKind, SandboxStoreError> {
    let next = &mutation.agent;
    let lease = current
        .operation_lease()
        .ok_or(SandboxStoreError::Conflict)?;
    if current.status != next.status {
        return match (current.status, next.status, lease.op_kind) {
            (AgentStatus::Starting, AgentStatus::Failed, MajorOpKind::StartAgent) => {
                Ok(PublicationKind::StartupFailure)
            }
            (AgentStatus::Stopping, AgentStatus::Stopped, MajorOpKind::StopAgent)
                if retired_process_absent =>
            {
                Ok(PublicationKind::Stop)
            }
            (AgentStatus::Deleting, AgentStatus::Deleted, MajorOpKind::DeleteAgent)
                if retired_process_absent =>
            {
                Ok(PublicationKind::Delete)
            }
            _ => Err(SandboxStoreError::Conflict),
        };
    }
    if next.work.attempts
        == current
            .work
            .attempts
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?
    {
        return Ok(PublicationKind::Retry);
    }
    if lease.op_kind != MajorOpKind::StartAgent {
        return Err(SandboxStoreError::Conflict);
    }
    if matches!(
        mutation.agent_logs.as_slice(),
        [AgentLogKind::SignInRequired { .. }]
    ) {
        return Ok(PublicationKind::StartupNotice);
    }
    if tree.base_commit.is_empty()
        && mutation
            .worktree
            .as_ref()
            .is_some_and(|tree| !tree.worktree.base_commit.is_empty())
    {
        return Ok(PublicationKind::WorkspaceBound);
    }
    if next.work.cleanup_debt.len() == current.work.cleanup_debt.len() + 1 {
        return Ok(PublicationKind::Intent);
    }
    Ok(PublicationKind::Advance)
}
