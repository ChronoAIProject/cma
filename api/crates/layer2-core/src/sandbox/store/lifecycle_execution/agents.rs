use super::*;
use crate::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use crate::sandbox::AgentStatus;

pub(super) fn validate_checkpoint_agents(
    sandbox: &Sandbox,
    agents: &[Agent],
    checkpoint: &SandboxCheckpointRef,
) -> Result<(), SandboxStoreError> {
    if agents.len() > MAX_SANDBOX_LIFECYCLE_AGENTS
        || agents
            .iter()
            .any(|agent| agent.sandbox_id != sandbox.id || agent.owner != sandbox.owner)
    {
        return Err(SandboxStoreError::Corrupt(
            "stored checkpoint agent lineage is inconsistent".into(),
        ));
    }
    if agents.iter().any(|agent| {
        matches!(
            agent.status,
            AgentStatus::Stopping | AgentStatus::Restarting | AgentStatus::Deleting
        )
    }) {
        return Err(SandboxStoreError::Conflict);
    }
    let live = agents
        .iter()
        .filter(|agent| agent.status.is_live())
        .map(|agent| {
            if agent.conversation.active_turn.is_some()
                || agent
                    .conversation
                    .operation
                    .as_ref()
                    .is_some_and(|operation| operation.blocks_dispatch())
                || !agent.work.is_settled()
                || agent.requested_stop_reason.is_some()
            {
                return Err(SandboxStoreError::Conflict);
            }
            let conversation_id = agent
                .conversation
                .conversation_id
                .as_ref()
                .ok_or(SandboxStoreError::Conflict)?;
            Ok((agent.id.clone(), conversation_id.clone()))
        })
        .collect::<Result<BTreeSet<_>, _>>()?;
    let captured = checkpoint
        .conversations
        .iter()
        .map(|conversation| {
            (
                conversation.agent_id.clone(),
                conversation.conversation_id.clone(),
            )
        })
        .collect::<BTreeSet<_>>();
    if live != captured {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

pub(super) fn validate_agent_change(
    sandbox: &Sandbox,
    current: &Agent,
    actual_last_seq: u64,
    change: &SandboxLifecycleAgentMutation,
    appended_at: &str,
    events: &[SandboxEventKind],
) -> Result<(), SandboxStoreError> {
    let next = &change.agent;
    let expected_revision = current
        .revision
        .checked_add(1)
        .ok_or(SandboxStoreError::Conflict)?;
    let expected_last_seq = current
        .conversation
        .last_seq
        .checked_add(u64::try_from(change.logs.len()).map_err(|_| SandboxStoreError::Conflict)?)
        .ok_or(SandboxStoreError::SequenceConflict)?;
    // The phase validator also requires an exact parent publication under this lease.
    let failed_reopen = current.status == AgentStatus::Paused && next.status == AgentStatus::Failed;
    if current.status == AgentStatus::Paused
        && matches!(next.status, AgentStatus::Ready | AgentStatus::Failed)
        && sandbox.in_flight_operation().is_none_or(|lease| {
            !matches!(
                lease.op_kind,
                MajorOpKind::ReviveSandbox | MajorOpKind::UpdateSandboxImage
            ) || lease.phase != OpExecPhase::Executing
        })
    {
        return Err(SandboxStoreError::Conflict);
    }
    let status_and_failure_match = if failed_reopen {
        next.failure.is_some()
    } else {
        current.status.is_live()
            && next.status.is_live()
            && (current.status == next.status || current.status.transition(next.status).is_ok())
            && current.failure == next.failure
    };
    // Reattachment preserves the receipt for the original Open. The parent
    // writer commits the replacement attachment under its own runtime fence.
    if change.logs.len() > MAX_AGENT_LOG_BATCH_SIZE
        || actual_last_seq != current.conversation.last_seq
        || change.expected_revision != current.revision
        || next.revision != expected_revision
        || next.conversation.last_seq != expected_last_seq
        || next.sandbox_id != sandbox.id
        || next.owner != sandbox.owner
        || !status_and_failure_match
        || current.work != next.work
        || !current.work.is_settled()
        || current.requested_stop_reason.is_some()
        || next.updated_at != appended_at
        || !agent_identity_fields_match(current, next)
    {
        return Err(SandboxStoreError::Conflict);
    }
    next.validate_conversation()
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;

    let _ = events;
    Ok(())
}

fn agent_identity_fields_match(current: &Agent, next: &Agent) -> bool {
    current.id == next.id
        && current.worktree_id == next.worktree_id
        && current.workspace_id == next.workspace_id
        && current.creation_key == next.creation_key
        && current.creation_fingerprint == next.creation_fingerprint
        && current.profile == next.profile
        && current.capabilities == next.capabilities
        && current.title == next.title
        && current.created_at == next.created_at
        && current.ready_at == next.ready_at
        && current.stopped_at == next.stopped_at
        && current.requested_stop_reason == next.requested_stop_reason
        && current.stop_reason == next.stop_reason
        && current.deleted_at == next.deleted_at
        && current.origin == next.origin
}
