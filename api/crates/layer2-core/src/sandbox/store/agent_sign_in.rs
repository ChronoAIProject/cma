use crate::profiles::ModelAccess;
use crate::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use crate::sandbox::{
    Agent, AgentLogKind, AgentStatus, Sandbox, SandboxSignInState, SandboxStatus,
};

use super::{AgentWorkMutation, SandboxStoreError};

/// Couple initial sign-in observations to an already validated agent-work publication.
pub fn apply_agent_sign_in(
    sandbox: &Sandbox,
    current: &Agent,
    mutation: &AgentWorkMutation,
) -> Result<Option<Sandbox>, SandboxStoreError> {
    let notice = match mutation.agent_logs.as_slice() {
        [AgentLogKind::SignInRequired { url, code, message }] => {
            if url.is_empty()
                || !valid_notice_text(url, 4096)
                || !code
                    .as_deref()
                    .is_none_or(|text| valid_notice_text(text, 512))
                || !message
                    .as_deref()
                    .is_none_or(|text| valid_notice_text(text, 4096))
            {
                return Err(SandboxStoreError::Conflict);
            }
            true
        }
        _ => false,
    };
    let opened =
        current.status == AgentStatus::Starting && mutation.agent.status == AgentStatus::Ready;
    if !notice && !opened {
        return Ok(None);
    }
    if sandbox.profile.content.model_access != ModelAccess::OwnCredentials {
        return if notice {
            Err(SandboxStoreError::Conflict)
        } else {
            Ok(None)
        };
    }
    let lease = current
        .operation_lease()
        .ok_or(SandboxStoreError::Conflict)?;
    if current.status != AgentStatus::Starting
        || (notice && mutation.agent.status != AgentStatus::Starting)
        || (opened && mutation.agent.operation_lease().is_some())
        || lease.op_kind != MajorOpKind::StartAgent
        || lease.phase != OpExecPhase::Executing
        || lease.op_id.is_empty()
        || lease.originating_fence() == 0
        || lease.originating_fence() > lease.op_fence
        || lease.op_fence != current.operation_fence()
        || lease.op_fence != mutation.fence
        || lease.owner_member != mutation.holder
        || mutation.expected_agent_revision != current.revision
        || mutation.agent.id != current.id
        || mutation.agent.owner != current.owner
        || mutation.agent.sandbox_id != current.sandbox_id
        || mutation.agent.workspace_id != current.workspace_id
        || mutation.agent.worktree_id != current.worktree_id
        || (notice && !super::agent_work_evidence_validation::open_intent_matches(current))
    {
        return Err(SandboxStoreError::Conflict);
    }
    if sandbox.id != current.sandbox_id
        || sandbox.owner != current.owner
        || sandbox.status != SandboxStatus::Active
        || sandbox.lifecycle.checkpoint_capture.is_some()
    {
        return Err(SandboxStoreError::Conflict);
    }
    let desired = if notice {
        SandboxSignInState::Required
    } else {
        SandboxSignInState::Complete
    };
    if sandbox.credential.sign_in == desired {
        return Ok(None);
    }
    let mut next = sandbox.clone();
    next.credential.sign_in = desired;
    next.revision = next
        .revision
        .checked_add(1)
        .ok_or(SandboxStoreError::Conflict)?;
    next.updated_at = next.updated_at.max(mutation.appended_at.clone());
    Ok(Some(next))
}

fn valid_notice_text(value: &str, limit: usize) -> bool {
    value.len() <= limit
        && !value
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\t'))
}
