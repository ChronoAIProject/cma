use cma_conversation_domain::queued_dispatch_recovery::{
    queued_dispatch_recovery, DispatchOperation, QueuedDispatch, QueuedDispatchRecovery,
};
use crate::seconds_from_rfc3339;

use super::agent_operation_dispatch::operation_log;
use super::queued_message::{
    QUEUED_MESSAGE_DISPATCH_GRACE_SECONDS, QUEUED_MESSAGE_RECOVERY_CODE,
    QUEUED_MESSAGE_RECOVERY_DETAIL,
};
use super::{
    Agent, AgentLogKind, AgentOperationError, AgentOperationFailure, AgentOperationIntent,
    AgentStatus, QueuedMessageState, Sandbox, SandboxStatus,
};

pub fn propose_stale_queue_recovery(
    sandbox: &Sandbox,
    current: &Agent,
    sequence: u64,
    at: &str,
) -> Result<(Agent, AgentLogKind), AgentOperationError> {
    let queue_index = require_stale_queue_dispatch(sandbox, current, sequence, at)?;
    let failure = AgentOperationFailure::new(
        QUEUED_MESSAGE_RECOVERY_CODE,
        QUEUED_MESSAGE_RECOVERY_DETAIL,
        at,
    )
    .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?;
    let mut next = current.clone();
    let operation = next
        .conversation
        .operation
        .as_mut()
        .ok_or(AgentOperationError::Conflict)?;
    operation
        .require_recovery(failure)
        .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?;
    let operation_sequence = operation.sequence;
    next.conversation.queued_messages[queue_index]
        .require_recovery()
        .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?;
    let log = operation_log(&next, operation_sequence)?;
    Ok((next, log))
}

fn require_stale_queue_dispatch(
    sandbox: &Sandbox,
    agent: &Agent,
    queued_message_sequence: u64,
    at: &str,
) -> Result<usize, AgentOperationError> {
    if agent.sandbox_id != sandbox.id || agent.owner != sandbox.owner {
        return Err(AgentOperationError::NotFound);
    }
    if sandbox.status != SandboxStatus::Active {
        return Err(AgentOperationError::StaleWorkAuthority);
    }
    let conversation = &agent.conversation;
    let queue_index = conversation
        .queued_messages
        .iter()
        .position(|message| message.sequence == queued_message_sequence);
    let first_unsettled = conversation
        .queued_messages
        .iter()
        .position(|message| message.state != QueuedMessageState::Delivered);
    let message = queue_index.map(|index| {
        let queued = &conversation.queued_messages[index];
        QueuedDispatch {
            first_unsettled: first_unsettled == Some(index),
            fenced: queued.state == QueuedMessageState::DispatchFenced,
            payload_sha256: &queued.payload_sha256,
            fenced_at: queued.dispatch_fenced_at.as_deref(),
        }
    });
    let operation = conversation
        .operation
        .as_ref()
        .map(|operation| DispatchOperation {
            fenced: operation.state == super::AgentOperationDelivery::DispatchFenced,
            in_active_turn: conversation.active_turn == Some(operation.turn_sequence),
            payload_sha256: match &operation.intent {
                AgentOperationIntent::SendMessage { payload_sha256 } => Some(payload_sha256),
                _ => None,
            },
            fenced_at: &operation.dispatch_fenced_at,
            fenced_seconds: seconds_from_rfc3339(&operation.dispatch_fenced_at),
        });
    let recovery = queued_dispatch_recovery(
        agent.status == AgentStatus::Working,
        message,
        operation,
        seconds_from_rfc3339(at),
        QUEUED_MESSAGE_DISPATCH_GRACE_SECONDS,
    );
    match (recovery, queue_index) {
        (QueuedDispatchRecovery::Recover, Some(index)) => Ok(index),
        (QueuedDispatchRecovery::Absent | QueuedDispatchRecovery::Recover, _) => Err(
            AgentOperationError::InvalidRequest("queued message is absent".into()),
        ),
        (QueuedDispatchRecovery::Conflict, _) => Err(AgentOperationError::Conflict),
        (QueuedDispatchRecovery::InvalidFence, _) => Err(AgentOperationError::Corrupt(
            "operation fence time is invalid".into(),
        )),
        (QueuedDispatchRecovery::InvalidObservation, _) => Err(
            AgentOperationError::InvalidRequest("recovery time is invalid".into()),
        ),
    }
}
