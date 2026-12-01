use super::*;
use crate::store::{
    agent_control_receipt::{has_owner_stop_receipt, owner_stop_operation},
    agent_log_segments::capture,
};
use layer2_core::sandbox::{SandboxStatus, WorkspaceStatus};

pub(super) async fn restart_first_message_turn(
    store: &MongoSandboxStore,
    current: &ControlSnapshot,
    scope: &mut TransactionScope<'_>,
) -> Result<Option<u64>, ApplyError> {
    let agent = &current.agent;
    let Some(turn) = agent.owner_restart_first_message_turn() else {
        return Ok(None);
    };
    let unsettled = || ApplyError::Domain(AgentControlStoreError::RestartTurnUnsettled);
    if !has_owner_stop_receipt(&current.row, agent) {
        return Err(unsettled());
    }
    if agent.conversation.active_turn == Some(turn) {
        return Ok(Some(turn));
    }
    let head = agent.conversation.last_seq;
    let interruption = head
        .checked_sub(1)
        .filter(|seq| *seq > turn)
        .ok_or_else(unsettled)?;
    let source = capture::capture_transaction(store, agent, scope)
        .await
        .map_err(log_error)?;
    let events = capture::points_transaction(store, &source, &[turn, interruption, head], scope)
        .await
        .map_err(log_error)?;
    let [started, ended, stopped] = events.as_slice() else {
        return Err(unsettled());
    };
    if !matches!(started.kind, AgentLogKind::TurnStarted { turn_sequence, .. } if turn_sequence == turn)
        || !matches!(ended.kind, AgentLogKind::TurnInterrupted { turn_sequence } if turn_sequence == turn)
        || !matches!(&stopped.kind, AgentLogKind::Stopped { reason } if reason == "owner")
        || agent.stopped_at.as_deref() != Some(stopped.appended_at.as_str())
        || ended.appended_at != stopped.appended_at
    {
        return Err(unsettled());
    }
    Ok(Some(turn))
}

pub(super) fn plan(
    current: &ControlSnapshot,
    request: &AgentRestartRequest,
    first_message_turn: Option<u64>,
) -> Result<(Agent, AgentRestartAcceptance, Vec<AgentLogKind>), AgentControlStoreError> {
    let source = request
        .observed_process
        .as_ref()
        .ok_or(AgentControlStoreError::Conflict)?;
    let agent = &current.agent;
    let sandbox = &current.sandbox;
    let home = sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .and_then(|home| home.identity().ok());
    if request.target.expected_status != AgentStatus::Stopped
        || agent.revision != request.target.expected_revision
        || current.workspace.status != WorkspaceStatus::Ready
        || sandbox.status != SandboxStatus::Active
        || !sandbox.credential.delivered
        || sandbox.lifecycle.operation.is_some()
        || sandbox.lifecycle.checkpoint_capture.is_some()
        || source.runtime.runtime.validate().is_err()
        || source.runtime.runtime.sandbox_id != sandbox.id.as_str()
        || home.as_ref() != Some(&source.runtime.runtime.home_identity)
        || sandbox.runtime.as_ref().is_none_or(|binding| {
            binding.boot_id.as_ref() != Some(&source.runtime.boot_id)
                || binding.provision_generation != Some(source.runtime.runtime.generation)
        })
        || current.worktree.revision != source.worktree_revision
        || current.workspace.revision != source.workspace_revision
        || sandbox.revision != source.sandbox_revision
        || agent.conversation.conversation_id.as_ref() != Some(&source.conversation_id)
        || !agent.work.receipts.contains(&source.predecessor_open)
        || !agent.work.receipts.contains(&source.predecessor_close)
    {
        return Err(AgentControlStoreError::Conflict);
    }
    let closed_at = layer2_core::seconds_from_rfc3339(&source.predecessor_close.completed_at)
        .ok_or(AgentControlStoreError::Conflict)?;
    if agent
        .stopped_at
        .as_deref()
        .and_then(layer2_core::seconds_from_rfc3339)
        .is_none_or(|stopped_at| closed_at > stopped_at)
        || agent
            .work
            .receipts
            .iter()
            .filter(|receipt| receipt.step == AgentWorkStep::CloseProcess)
            .count()
            != 1
    {
        return Err(AgentControlStoreError::Conflict);
    }
    let next_incarnation = successor(agent, source).ok_or(AgentControlStoreError::Conflict)?;
    if !agent
        .close_process_request()
        .is_ok_and(|close| close.operation_id == source.predecessor_close.operation_id)
    {
        return Err(AgentControlStoreError::Conflict);
    }
    let has_stopped_turn = agent.conversation.active_turn.is_some();
    if has_stopped_turn && !has_owner_stop_receipt(&current.row, agent) {
        return Err(AgentControlStoreError::RestartTurnUnsettled);
    }
    let (next, events) = match first_message_turn {
        Some(turn) => agent
            .plan_owner_restart_after_interruption(
                &current.worktree,
                request.requested_at.clone(),
                turn,
            )
            .map_err(|_| AgentControlStoreError::RestartTurnUnsettled)?,
        None => {
            let (next, interruption) = agent
                .plan_owner_restart(&current.worktree, request.requested_at.clone())
                .map_err(|_| {
                    if has_stopped_turn {
                        AgentControlStoreError::RestartTurnUnsettled
                    } else {
                        AgentControlStoreError::Conflict
                    }
                })?;
            (next, interruption.into_iter().collect())
        }
    };
    let acceptance = AgentRestartAcceptance {
        operation_id: receipts::operation_id(&request.claim),
        agent_id: agent.id.clone(),
        worktree_id: agent.worktree_id.clone(),
        revision: next.revision,
        accepted_at: request.requested_at.clone(),
        source: source.clone(),
        next_incarnation,
        predecessor_stop_operation: owner_stop_operation(&current.receipts)
            .ok_or(AgentControlStoreError::Conflict)?
            .to_owned(),
    };
    Ok((next, acceptance, events))
}
