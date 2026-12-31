//! Durable output receipt validation and guarded checkpoint commits.
use super::DurableAgentUpdateRecorder;
use crate::sandbox::store::{
    AgentConversationCapacitySettlement, AgentConversationMutation, AgentMessageCheckpoint,
    AgentReopenGuard, SandboxStoreError,
};
use crate::sandbox::task_status::delivery_stage;
use crate::sandbox::{Agent, AgentConversationError, AgentUpdateOutcome};
use cma_conversation_domain::output_commit::{
    prompt_is_finished, proves_prompt_origin, publishes_head, restart_effect,
    retires_queued_message, RestartEffect, RestartUpdate,
};
use cma_conversation_domain::receipt_position::{
    keeps_recorded_receipt, receipt_step, supports_reopened_output, valid_receipt_shape,
    ReceiptStep, RecordedReceipt,
};
use layer3_adapter::{ConversationUpdate, SessionUpdate};
use sha2::{Digest, Sha256};

/// A fresh process loads the retained conversation before the owner can send
/// another turn. Commit those transport receipts without replaying the history
/// into the Agent log. Live turn evidence still requires a published attachment.
pub(super) fn owner_restart_effect(
    update: Option<&ConversationUpdate>,
) -> Result<Option<&ConversationUpdate>, AgentConversationError> {
    let kind = match update {
        None | Some(ConversationUpdate::Metadata(_)) => RestartUpdate::Bookkeeping,
        Some(ConversationUpdate::Said(
            SessionUpdate::UserMessageChunk(_)
            | SessionUpdate::AgentThoughtChunk(_)
            | SessionUpdate::Plan(_)
            | SessionUpdate::UsageUpdate(_)
            | SessionUpdate::SessionInfoUpdate(_)
            | SessionUpdate::AvailableCommandsUpdate(_)
            | SessionUpdate::ConfigOptionUpdate(_)
            | SessionUpdate::CurrentModeUpdate(_),
        ))
        | Some(ConversationUpdate::Usage(_)) => RestartUpdate::History,
        Some(ConversationUpdate::WithoutPromptEvidence(update))
            if matches!(
                update.effect(),
                ConversationUpdate::Said(
                    SessionUpdate::AgentMessageChunk(_)
                        | SessionUpdate::ToolCall(_)
                        | SessionUpdate::ToolCallUpdate(_)
                )
            ) =>
        {
            RestartUpdate::UnpromptedOutput
        }
        _ => RestartUpdate::LiveOutput,
    };
    match restart_effect(kind) {
        RestartEffect::Keep => Ok(update),
        RestartEffect::ReceiptOnly => Ok(None),
        RestartEffect::Refuse => Err(AgentConversationError::ReopenOutputDiscontinuity),
    }
}

pub(super) fn update_parts(
    update: &layer3_adapter::ConversationUpdate,
) -> (
    Option<&layer3_adapter::RuntimeOutputSource>,
    Option<&layer3_adapter::ConversationUpdate>,
) {
    let delivery = update.delivery();
    (
        delivery.receipt.map(|receipt| &receipt.source),
        delivery.effect,
    )
}

impl DurableAgentUpdateRecorder {
    pub(super) async fn commit_output(
        &self,
        current: Agent,
        previous: Option<AgentMessageCheckpoint>,
        next: AgentMessageCheckpoint,
        mut mutation: Option<AgentConversationMutation>,
        guard: Option<&AgentReopenGuard>,
        identified_terminal: bool,
    ) -> Result<AgentUpdateOutcome, SandboxStoreError> {
        let id = current.id.clone();
        let result = if let Some(guard) = guard {
            if let Some(mutation) = &mut mutation {
                mutation.runtime_generation = current
                    .conversation
                    .runtime_generation
                    .ok_or(SandboxStoreError::Conflict)?;
                mutation.agent.conversation.runtime_generation =
                    current.conversation.runtime_generation;
            }
            self.store
                .commit_agent_reopen_update(current, previous, next, mutation, guard.clone())
                .await
        } else if mutation.is_none() {
            self.store
                .commit_agent_message_update(current, previous, next, None)
                .await
        } else {
            let result = self
                .store
                .commit_agent_message_update(
                    current.clone(),
                    previous.clone(),
                    next.clone(),
                    mutation.clone(),
                )
                .await;
            match (result, mutation) {
                (Err(SandboxStoreError::AgentLogCapacityExceeded), Some(mutation)) => {
                    let settlement = AgentConversationCapacitySettlement::new(
                        current,
                        previous,
                        next,
                        mutation,
                        identified_terminal,
                    )?;
                    self.store.commit_agent_capacity_update(settlement).await
                }
                (result, _) => result,
            }
        };
        if result
            .as_ref()
            .is_ok_and(|outcome| publishes_head(outcome.appended.len(), outcome.turn_closed))
        {
            self.live.publish_head(&id);
        }
        result
    }
}

pub(super) fn output_replayed(
    source: &layer3_adapter::RuntimeOutputSource,
    current: &Agent,
    previous: Option<&AgentMessageCheckpoint>,
    reopen: bool,
) -> Result<bool, AgentConversationError> {
    // The Agent and checkpoint come from one snapshot. An older generation
    // establishes absence of a replacement cursor only for this conversation.
    let verified = || {
        reopen
            && previous.is_none_or(|checkpoint| {
                checkpoint.validate().is_ok()
                    && checkpoint.native_conversation_id == source.native_conversation_id
                    && supports_reopened_output(
                        checkpoint.runtime_generation,
                        current.conversation.runtime_generation,
                        checkpoint.after_seq,
                        current.conversation.last_seq,
                        checkpoint.matches(current),
                    )
            })
    };
    let previous = previous
        .filter(|checkpoint| {
            checkpoint.native_conversation_id == source.native_conversation_id
                && Some(checkpoint.runtime_generation) == current.conversation.runtime_generation
        })
        .and_then(|checkpoint| checkpoint.output.as_ref());
    output_position_replayed(
        source,
        current.conversation.conversation_id.as_deref(),
        previous,
        verified,
    )
}

pub(super) fn output_position_replayed(
    source: &layer3_adapter::RuntimeOutputSource,
    conversation_id: Option<&str>,
    previous: Option<&layer3_adapter::RuntimeOutputSource>,
    verified: impl FnOnce() -> bool,
) -> Result<bool, AgentConversationError> {
    let invalid = || {
        AgentConversationError::Corrupt(
            "runtime output receipt is not contiguous with its conversation".into(),
        )
    };
    if conversation_id != Some(&source.native_conversation_id)
        || uuid::Uuid::parse_str(&source.stream_id).is_err()
        || !valid_receipt_shape(
            &source.native_conversation_id,
            source.cursor,
            &source.payload_sha256,
        )
    {
        return Err(invalid());
    }
    let discontinuity = || {
        if verified() && !source.native_conversation_id.is_empty() {
            AgentConversationError::ReopenOutputDiscontinuity
        } else {
            invalid()
        }
    };
    let recorded = previous.map(|previous| RecordedReceipt {
        same_stream: previous.stream_id == source.stream_id,
        cursor: previous.cursor,
        same_payload: previous.payload_sha256 == source.payload_sha256,
    });
    match receipt_step(recorded, source.cursor) {
        ReceiptStep::Next => Ok(false),
        ReceiptStep::Replayed => Ok(true),
        ReceiptStep::Discontinuous => Err(discontinuity()),
    }
}

impl DurableAgentUpdateRecorder {
    /// A terminal prompt can retire only the queue item named by its immutable TurnStarted event.
    pub(super) async fn prune_completed_queued_message(
        &self,
        current: &Agent,
        next: &mut Agent,
        logs: &[crate::sandbox::AgentLogKind],
    ) -> Result<(), AgentConversationError> {
        use crate::sandbox::{AgentLogKind, AgentOperationIntent, QueuedMessageState};
        let Some(turn) = current.conversation.active_turn else {
            return Ok(());
        };
        let Some(operation) = next.conversation.operation.as_ref() else {
            return Ok(());
        };
        let AgentOperationIntent::SendMessage { payload_sha256 } = &operation.intent else {
            return Ok(());
        };
        let completes = logs.contains(&AgentLogKind::TurnCompleted {
            turn_sequence: turn,
        });
        let delivered = next
            .conversation
            .queued_messages
            .iter()
            .any(|message| message.state == QueuedMessageState::Delivered);
        if !prompt_is_finished(
            turn,
            operation.turn_sequence,
            delivery_stage(operation.state),
            completes,
            delivered,
        ) {
            return Ok(());
        }
        let Some(entry) = self
            .store
            .agent_log_entry(&current.id, turn)
            .await
            .map_err(store_error)?
        else {
            return Ok(());
        };
        let AgentLogKind::TurnStarted {
            turn_sequence,
            origin_key: Some(origin),
            ..
        } = entry.kind
        else {
            return Ok(());
        };
        if !proves_prompt_origin(
            entry.agent_id == current.id,
            entry.seq,
            turn_sequence,
            turn,
            entry.appended_at == operation.dispatch_fenced_at,
        ) {
            return Ok(());
        }
        let Some(sequence) =
            crate::sandbox::queued_message::queued_message_origin_sequence(&origin)
        else {
            return Ok(());
        };
        next.conversation.queued_messages.retain(|message| {
            !retires_queued_message(
                message.sequence,
                sequence,
                message.state == QueuedMessageState::Delivered,
                &message.payload_sha256 == payload_sha256,
                message.dispatch_fenced_at.as_deref()
                    == Some(operation.dispatch_fenced_at.as_str()),
            )
        });
        Ok(())
    }
}

pub(super) fn is_identity_terminal_for_current(
    current: &Agent,
    update: Option<&layer3_adapter::ConversationUpdate>,
) -> bool {
    let Some(update) = update else { return false };
    let update = match update.effect() {
        layer3_adapter::ConversationUpdate::WithoutPromptEvidence(update) => update.effect(),
        update => update,
    };
    let prompt_id = match update {
        layer3_adapter::ConversationUpdate::TurnEndedForPrompt { prompt_id, .. }
        | layer3_adapter::ConversationUpdate::FailedForPrompt { prompt_id, .. } => prompt_id,
        _ => return false,
    };
    let (Some(conversation), Some(generation), Some(turn)) = (
        current.conversation.conversation_id.as_deref(),
        current.conversation.runtime_generation,
        current.conversation.active_turn,
    ) else {
        return false;
    };
    layer3_adapter::PromptIdentity::new(conversation, generation, turn) == *prompt_id
}

pub(super) fn output_source_for_checkpoint(
    source: Option<&layer3_adapter::RuntimeOutputSource>,
    previous: Option<&AgentMessageCheckpoint>,
    runtime_generation: u64,
    identity_terminal: bool,
) -> Option<layer3_adapter::RuntimeOutputSource> {
    let previous = previous
        .filter(|checkpoint| checkpoint.runtime_generation == runtime_generation)
        .and_then(|checkpoint| checkpoint.output.as_ref());
    let kept = keeps_recorded_receipt(
        source.map(|source| source.cursor),
        previous.map(|previous| previous.cursor),
        identity_terminal,
    );
    let latest = if kept { previous } else { source };
    latest.cloned()
}

pub(super) fn store_error(error: SandboxStoreError) -> AgentConversationError {
    match error {
        SandboxStoreError::NotFound => AgentConversationError::NotFound,
        SandboxStoreError::InvalidTransaction(detail) => {
            AgentConversationError::InvalidState(detail)
        }
        SandboxStoreError::AgentLogCapacityExceeded => AgentConversationError::CapacityExceeded,
        SandboxStoreError::Corrupt(detail) => AgentConversationError::Corrupt(detail),
        other => AgentConversationError::Unavailable(other.to_string()),
    }
}

pub(super) fn fingerprint(
    source: Option<&layer3_adapter::RuntimeOutputSource>,
    update: Option<&layer3_adapter::ConversationUpdate>,
) -> String {
    source.map_or_else(
        || {
            format!(
                "{:x}",
                Sha256::digest(
                    format!("{:?}", update.as_ref().expect("legacy update is present")).as_bytes()
                )
            )
        },
        |source| format!("{:x}", Sha256::digest(format!("{source:?}").as_bytes())),
    )
}
