use super::agent_work_transition_validation::PublicationKind;
use super::{AgentWorkMutation, SandboxStoreError};
use crate::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use crate::sandbox::{Agent, AgentStatus};

pub(super) fn immutable_agent_fields_changed(current: &Agent, next: &Agent) -> bool {
    current.work.worktree_recoveries != next.work.worktree_recoveries
        || current.id != next.id
        || current.worktree_id != next.worktree_id
        || current.workspace_id != next.workspace_id
        || current.sandbox_id != next.sandbox_id
        || current.owner != next.owner
        || current.creation_key != next.creation_key
        || current.creation_fingerprint != next.creation_fingerprint
        || current.profile != next.profile
        || current.conversation.managed_guidance_revision
            != next.conversation.managed_guidance_revision
        || current.conversation.preferences != next.conversation.preferences
        || current.conversation.settings != next.conversation.settings
        || current.conversation.turn_timeout != next.conversation.turn_timeout
        || current.capabilities != next.capabilities
        || current.title != next.title
        || current.created_at != next.created_at
        || current.origin != next.origin
}

pub(super) fn first_message_matches(
    current: &Agent,
    next: &Agent,
    mutation: &super::AgentWorkMutation,
    kind: super::agent_work_transition_validation::PublicationKind,
) -> Result<bool, super::SandboxStoreError> {
    use super::agent_work_transition_validation::PublicationKind;
    let mut expected = current.conversation.first_message.clone();
    if kind == PublicationKind::StartupFailure
        && (current.work.original_open.is_some()
            || current.work.cleanup_debt.iter().any(|debt| debt.is_open()))
    {
        if let Some(first) = expected.as_mut() {
            first
                .fail_startup(mutation.appended_at.clone())
                .map_err(|_| super::SandboxStoreError::Conflict)?;
        }
    }
    Ok(expected == next.conversation.first_message)
}

pub(super) fn validate_agent_delta(
    current: &Agent,
    next: &Agent,
    mutation: &AgentWorkMutation,
    kind: PublicationKind,
) -> Result<(), SandboxStoreError> {
    let identity_changed = current.conversation.conversation_id
        != next.conversation.conversation_id
        || current.conversation.runtime_generation != next.conversation.runtime_generation;
    let opened = kind == PublicationKind::Advance
        && current.status == AgentStatus::Starting
        && current.conversation.conversation_id.is_none()
        && current.conversation.runtime_generation.is_none()
        && current.work.original_open.is_none()
        && next.conversation.conversation_id.is_some()
        && next.conversation.runtime_generation == Some(1)
        && current.operation_lease().is_some_and(|lease| {
            lease.op_kind == MajorOpKind::StartAgent
                && lease.phase == OpExecPhase::Executing
                && lease.op_fence == mutation.fence
                && lease.owner_member == mutation.holder
                && next.work.original_open.as_ref().is_some_and(|receipt| {
                    receipt.operation_id
                        == lease
                            .effect_keys(current.id.as_str())
                            .supervisor_operation_key("open_agent_complete")
                            .as_str()
                        && receipt.completed_at == mutation.appended_at
                })
        });
    let interaction_matches = match mutation.agent_logs.first() {
        Some(crate::sandbox::AgentLogKind::TurnInterrupted { .. })
            if kind == PublicationKind::Stop =>
        {
            let mut expected = current.clone();
            let expected_logs = expected
                .settle_owner_stop(&mutation.appended_at)
                .map_err(|_| SandboxStoreError::Conflict)?;
            expected_logs == mutation.agent_logs[..mutation.agent_logs.len() - 1]
                && expected.conversation.active_turn == next.conversation.active_turn
                && expected.conversation.observations == next.conversation.observations
                && expected.conversation.first_message == next.conversation.first_message
        }
        _ => {
            current.conversation.active_turn == next.conversation.active_turn
                && first_message_matches(current, next, mutation, kind)?
        }
    };
    if !interaction_matches
        || current.conversation.operation != next.conversation.operation
        || current.conversation.queued_messages != next.conversation.queued_messages
        || (identity_changed && !opened)
    {
        return Err(SandboxStoreError::Conflict);
    }
    let unchanged = current.status == next.status
        && current.failure == next.failure
        && current.ready_at == next.ready_at
        && current.stopped_at == next.stopped_at
        && current.requested_stop_reason == next.requested_stop_reason
        && current.stop_reason == next.stop_reason
        && current.deleted_at == next.deleted_at;
    let exact = match kind {
        PublicationKind::Intent
        | PublicationKind::StartupNotice
        | PublicationKind::Retry
        | PublicationKind::WorkspaceBound
        | PublicationKind::Advance => unchanged,
        PublicationKind::Ready => {
            current.failure == next.failure
                && next.ready_at.as_deref() == Some(&mutation.appended_at)
                && current.stopped_at == next.stopped_at
                && current.requested_stop_reason == next.requested_stop_reason
                && current.stop_reason == next.stop_reason
                && current.deleted_at == next.deleted_at
        }
        PublicationKind::StartupFailure => {
            current.failure.is_none()
                && next.failure.is_some()
                && current.ready_at == next.ready_at
                && current.stopped_at == next.stopped_at
                && current.requested_stop_reason == next.requested_stop_reason
                && current.stop_reason == next.stop_reason
                && current.deleted_at == next.deleted_at
        }
        PublicationKind::Stop => {
            current.failure == next.failure
                && current.ready_at == next.ready_at
                && next.stopped_at.as_deref() == Some(&mutation.appended_at)
                && next.requested_stop_reason.is_none()
                && next.stop_reason.as_ref() == current.requested_stop_reason.as_ref()
                && current.deleted_at == next.deleted_at
        }
        PublicationKind::Delete => {
            current.failure == next.failure
                && current.ready_at == next.ready_at
                && current.stopped_at == next.stopped_at
                && current.requested_stop_reason == next.requested_stop_reason
                && current.stop_reason == next.stop_reason
                && next.deleted_at.as_deref() == Some(&mutation.appended_at)
        }
    };
    if exact {
        Ok(())
    } else {
        Err(SandboxStoreError::Conflict)
    }
}
