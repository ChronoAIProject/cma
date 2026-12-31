use cma_conversation_domain::queued_dispatch_recovery::{
    queued_dispatch_recovery, DispatchOperation, QueuedDispatch, QueuedDispatchRecovery,
};
use layer3_adapter::{ContentBlock, ConversationInput};

use crate::{seconds_from_rfc3339, AgentId, RuntimeCapability};

use super::agent_operation_dispatch::{
    new_operation, next_sequence, operation_log, runtime_target, PreWriteRollback,
    PreparedAgentOperation,
};
use super::agent_operation_service::operation_store_error;
use super::queued_message::{
    queued_message_origin, QUEUED_MESSAGE_DISPATCH_GRACE_SECONDS, QUEUED_MESSAGE_RECOVERY_CODE,
    QUEUED_MESSAGE_RECOVERY_DETAIL,
};
use super::store::{AgentStore, SandboxMutationGuard};
use super::{
    Agent, AgentLogKind, AgentOperationError, AgentOperationFailure, AgentOperationIntent,
    AgentOperationReceipt, AgentOperationService, AgentStatus, QueuedMessageState, Sandbox,
    SandboxStatus,
};

impl AgentOperationService {
    /// Dispatch an existing FIFO item once its parent has published Active.
    pub async fn dispatch_lifecycle_queued_message(
        &self,
        sandbox: &Sandbox,
        agent_id: &AgentId,
        queued_message_sequence: u64,
        at: String,
    ) -> Result<AgentOperationReceipt, AgentOperationError> {
        let current = AgentStore::get_agent(self.store.as_ref(), agent_id)
            .await
            .map_err(operation_store_error)?
            .ok_or(AgentOperationError::NotFound)?;
        let prepared = self
            .fence_lifecycle_queue_item(sandbox, current, queued_message_sequence, at)
            .await?;
        self.dispatch_prepared(prepared).await
    }

    /// Retire a dispatch fence whose runtime-write outcome outlived its grace period.
    ///
    /// This never retries the runtime input. Later runtime evidence or a late confirmed
    /// receipt may still promote the operation and queue item to a delivered state.
    pub async fn recover_stale_lifecycle_queue_dispatch(
        &self,
        sandbox: &Sandbox,
        agent_id: &AgentId,
        queued_message_sequence: u64,
        at: String,
    ) -> Result<(), AgentOperationError> {
        let current = AgentStore::get_agent(self.store.as_ref(), agent_id)
            .await
            .map_err(operation_store_error)?
            .ok_or(AgentOperationError::NotFound)?;
        let (next_agent, log) =
            propose_stale_queue_recovery(sandbox, &current, queued_message_sequence, &at)?;
        self.commit_admission(
            &current,
            next_agent,
            vec![log],
            at,
            SandboxMutationGuard::capture(sandbox),
        )
        .await
        .map(|_| ())
    }

    async fn fence_lifecycle_queue_item(
        &self,
        sandbox: &Sandbox,
        current: Agent,
        queued_message_sequence: u64,
        at: String,
    ) -> Result<PreparedAgentOperation, AgentOperationError> {
        require_queue_dispatchable(sandbox, &current, queued_message_sequence)?;
        self.require_model_credit()?;
        let target = runtime_target(&current)?;
        let operation_sequence = next_sequence(current.conversation.last_seq)?;
        let turn_sequence = operation_sequence
            .checked_add(1)
            .ok_or_else(|| AgentOperationError::Corrupt("agent turn sequence overflow".into()))?;
        let content = current
            .conversation
            .queued_messages
            .iter()
            .find(|message| message.sequence == queued_message_sequence)
            .expect("the exact queue item was validated")
            .content
            .clone();

        let mut next_agent = current.clone();
        let queued = next_agent
            .conversation
            .queued_messages
            .iter_mut()
            .find(|message| message.sequence == queued_message_sequence)
            .expect("the exact queue item was validated");
        queued
            .fence_dispatch(at.clone())
            .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?;
        next_agent.conversation.operation = Some(new_operation(
            operation_sequence,
            &target,
            turn_sequence,
            AgentOperationIntent::send_message(&content),
            &at,
        )?);
        next_agent.conversation.active_turn = Some(turn_sequence);
        next_agent
            .transition(AgentStatus::Working, at.clone(), None)
            .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?;
        let logs = vec![
            operation_log(&next_agent, operation_sequence)?,
            AgentLogKind::TurnStarted {
                model: Some(current.settings().model),
                turn_sequence,
                origin_key: Some(queued_message_origin(queued_message_sequence)),
            },
            AgentLogKind::StatusChanged {
                from: AgentStatus::Ready,
                to: AgentStatus::Working,
            },
        ];
        self.commit_admission(
            &current,
            next_agent,
            logs,
            at,
            SandboxMutationGuard::capture(sandbox),
        )
        .await?;

        let prompt_id = layer3_adapter::PromptIdentity::new(
            &target.conversation_id,
            target.runtime_generation,
            turn_sequence,
        );
        Ok(PreparedAgentOperation {
            target,
            operation_sequence,
            turn_sequence,
            required: vec![RuntimeCapability::Conversation],
            input: ConversationInput::RecoverablePrompt {
                content: vec![ContentBlock::from(content)],
                prompt_id,
            },
            rollback: PreWriteRollback::NewTurn,
            queued_message_sequence: Some(queued_message_sequence),
        })
    }
}

pub(super) fn propose_stale_queue_recovery(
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

fn require_queue_dispatchable(
    sandbox: &Sandbox,
    agent: &Agent,
    queued_message_sequence: u64,
) -> Result<(), AgentOperationError> {
    if agent.sandbox_id != sandbox.id || agent.owner != sandbox.owner {
        return Err(AgentOperationError::NotFound);
    }
    if sandbox.status != SandboxStatus::Active {
        return Err(AgentOperationError::StaleWorkAuthority);
    }
    if agent.status != AgentStatus::Ready {
        return Err(AgentOperationError::StatusConflict {
            status: agent.status,
        });
    }
    if agent.conversation.active_turn.is_some()
        || !agent.work.is_settled()
        || agent.requested_stop_reason.is_some()
        || agent
            .conversation
            .operation
            .as_ref()
            .is_some_and(|operation| operation.blocks_dispatch())
    {
        return Err(AgentOperationError::Conflict);
    }
    let next = agent
        .conversation
        .queued_messages
        .iter()
        .find(|message| message.state != QueuedMessageState::Delivered)
        .ok_or_else(|| AgentOperationError::InvalidRequest("queued message is absent".into()))?;
    if next.sequence != queued_message_sequence || next.state != QueuedMessageState::Queued {
        return Err(AgentOperationError::Conflict);
    }
    Ok(())
}
