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
    let notice = matches!(
        mutation.agent_logs.as_slice(),
        [AgentLogKind::SignInRequired { .. }]
    );
    let startup = current.status == AgentStatus::Starting
        && current.operation_lease().is_some_and(|lease| {
            lease.op_kind == MajorOpKind::StartAgent
                && lease.phase == OpExecPhase::Executing
                && lease.op_fence == mutation.fence
                && lease.op_fence == current.operation_fence()
                && lease.owner_member == mutation.holder
        });
    let opened = startup
        && mutation.agent.status == AgentStatus::Ready
        && mutation.agent.operation_lease().is_none();
    if !notice && !opened {
        return Ok(None);
    }
    if !startup
        || (notice && !super::agent_work_evidence_validation::open_intent_matches(current))
        || sandbox.id != current.sandbox_id
        || sandbox.owner != current.owner
        || sandbox.status != SandboxStatus::Active
        || sandbox.lifecycle.checkpoint_capture.is_some()
    {
        return Err(SandboxStoreError::Conflict);
    }
    if sandbox.profile.content.model_access != ModelAccess::OwnCredentials {
        return if notice {
            Err(SandboxStoreError::Conflict)
        } else {
            Ok(None)
        };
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
