use layer2_core::sandbox::{
    AgentRuntimeInput as ConversationInput,
    AgentRuntimeContentBlock as ContentBlock,
    AgentRuntimeSendOutcome as ConversationSendOutcome,
    AgentRuntimePromptIdentity as PromptIdentity,
};

use cma_sandbox_domain::agent_work_authority::AgentWorkAuthority;
use layer2_core::{now_rfc3339, RuntimeCapability};

use super::agent_operation_service::{operation_store_error, MAX_OPERATION_COMMIT_RETRIES};
use super::agent_operation_settlement::settlement_error;
use super::first_message_service::{
    first_message_failure, first_message_log, observed_dispatch, require_work_authority,
    FirstMessageDispatchOutcome,
};
use layer2_core::sandbox::store::AgentStore;
use super::{
    Agent, AgentLogKind, AgentOperationError, AgentOperationService, AgentRuntimeTarget,
    AgentStatus, FirstMessageRecord,
};
use crate::first_message::rules::{
    first_message_fence, first_message_prompt, first_message_settlement, SendResult, Settlement,
};
use crate::operation_outcome::rules::SettlementOrigin;

pub(super) struct PreparedFirstMessage {
    pub(super) target: AgentRuntimeTarget,
    pub(super) authority: AgentWorkAuthority,
    pub(super) record: FirstMessageRecord,
}

enum FirstMessageSend {
    PreWrite,
    Confirmed,
    Ambiguous(String),
}

impl AgentOperationService {
    // formal: core — Require the current owner and original fence before sending a prompt for the checked admitted turn. | first_message::rules::first_message_prompt
    pub(super) async fn send_first_message(
        &self,
        prepared: PreparedFirstMessage,
    ) -> Result<FirstMessageDispatchOutcome, AgentOperationError> {
        let current = AgentStore::get_agent(self.store.as_ref(), &prepared.target.agent_id)
            .await
            .map_err(operation_store_error)?
            .ok_or(AgentOperationError::NotFound)?;
        require_work_authority(&current, &prepared.authority)?;
        require_exact_first_message_fence(&current, &prepared.record)?;
        self.store
            .require_legacy_first_message(&current)
            .await
            .map_err(operation_store_error)?;
        let (conversation, generation, turn) = first_message_prompt(
            &prepared.target.conversation_id,
            prepared.target.runtime_generation,
            prepared.record.turn_sequence,
        )
        .ok_or_else(|| AgentOperationError::Corrupt("first message has no admitted turn".into()))?;
        let prompt_id = PromptIdentity::new(conversation, generation, turn);
        let classification = match self.runtimes.resolve(&prepared.target).await {
            Ok(connection) => match connection
                .capabilities
                .require([RuntimeCapability::Conversation])
            {
                Ok(()) => match connection
                    .input
                    .send_classified(ConversationInput::RecoverablePrompt {
                        content: vec![ContentBlock::from(prepared.record.text.clone())],
                        prompt_id,
                    })
                    .await
                {
                    ConversationSendOutcome::PreWriteFailure(_) => FirstMessageSend::PreWrite,
                    ConversationSendOutcome::WriteConfirmed => FirstMessageSend::Confirmed,
                    ConversationSendOutcome::Ambiguous(error) => {
                        FirstMessageSend::Ambiguous(error.to_string())
                    }
                },
                Err(_) => FirstMessageSend::PreWrite,
            },
            Err(_) => FirstMessageSend::PreWrite,
        };
        self.settle_first_message(prepared, classification).await
    }

    // formal: core — Settle the retained send and release an active turn only when the checked reply authorizes it. | first_message::rules::first_message_settlement
    async fn settle_first_message(
        &self,
        prepared: PreparedFirstMessage,
        classification: FirstMessageSend,
    ) -> Result<FirstMessageDispatchOutcome, AgentOperationError> {
        for _ in 0..MAX_OPERATION_COMMIT_RETRIES {
            let current = AgentStore::get_agent(self.store.as_ref(), &prepared.target.agent_id)
                .await
                .map_err(outcome_error)?
                .ok_or(AgentOperationError::NotFound)?;
            let record = current.conversation.first_message.as_ref();
            let send = match &classification {
                FirstMessageSend::Confirmed => SendResult::Confirmed,
                FirstMessageSend::PreWrite => SendResult::PreWrite,
                FirstMessageSend::Ambiguous(detail) => SendResult::Ambiguous(detail),
            };
            let settlement = first_message_settlement(
                record.map(observed_dispatch),
                observed_dispatch(&prepared.record),
                (current.status, current.conversation.active_turn),
                send,
            );
            match settlement {
                Settlement::Missing => {
                    return Err(AgentOperationError::Corrupt(
                        "first message disappeared".into(),
                    ))
                }
                Settlement::Changed => {
                    return Err(AgentOperationError::OutcomeUnavailable(
                        "first-message dispatch identity changed".into(),
                    ))
                }
                Settlement::AlreadyAccepted => {
                    return Ok(FirstMessageDispatchOutcome::Accepted(
                        record.expect("checked").clone(),
                    ))
                }
                Settlement::AlreadyRecovering => {
                    return Ok(FirstMessageDispatchOutcome::RecoveryRequired(
                        record.expect("checked").clone(),
                    ))
                }
                Settlement::AlreadyQueued => {
                    return Ok(FirstMessageDispatchOutcome::Retryable(
                        record.expect("checked").clone(),
                    ))
                }
                Settlement::ConfirmWrite | Settlement::Retry { .. } | Settlement::Recover(_) => {}
            }
            let at = now_rfc3339();
            let mut next = current.clone();
            let next_record = next
                .conversation
                .first_message
                .as_mut()
                .expect("the record was checked");
            match settlement {
                Settlement::ConfirmWrite => next_record
                    .mark_write_confirmed(at.clone())
                    .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?,
                Settlement::Retry { .. } => next_record
                    .retry_after_pre_write_failure()
                    .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?,
                Settlement::Recover(detail) => next_record
                    .require_recovery(first_message_failure(
                        "first_message_write_ambiguous",
                        detail,
                        false,
                        &at,
                    )?)
                    .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?,
                _ => unreachable!("only unsettled effects reach the writer"),
            }
            let settled = next_record.clone();
            let mut logs = vec![first_message_log(&settled)];
            if matches!(settlement, Settlement::Retry { reset_turn: true }) {
                next.conversation.active_turn = None;
                next.transition(AgentStatus::Ready, at.clone(), None)
                    .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?;
                logs.push(AgentLogKind::StatusChanged {
                    from: AgentStatus::Working,
                    to: AgentStatus::Ready,
                });
            }
            match self.commit_change(&current, next, logs, at).await {
                Ok(_) => {
                    return Ok(match settlement {
                        Settlement::ConfirmWrite => FirstMessageDispatchOutcome::Accepted(settled),
                        Settlement::Retry { .. } => FirstMessageDispatchOutcome::Retryable(settled),
                        Settlement::Recover(_) => {
                            FirstMessageDispatchOutcome::RecoveryRequired(settled)
                        }
                        _ => unreachable!("only unsettled effects reach the writer"),
                    });
                }
                Err(AgentOperationError::Conflict) => continue,
                Err(error) => return Err(settlement_error(SettlementOrigin::FirstMessage, error)),
            }
        }
        Err(AgentOperationError::OutcomeUnavailable(
            "agent changed during every first-message outcome commit".into(),
        ))
    }
}

// formal: core — Require the original persisted dispatch fence immediately before sending. | first_message::rules::first_message_fence
fn require_exact_first_message_fence(
    agent: &Agent,
    expected: &FirstMessageRecord,
) -> Result<(), AgentOperationError> {
    let matches = first_message_fence(
        agent
            .conversation
            .first_message
            .as_ref()
            .map(observed_dispatch),
        observed_dispatch(expected),
    );
    matches
        .then_some(())
        .ok_or_else(|| AgentOperationError::OutcomeUnavailable("dispatch fence changed".into()))
}

// formal: core — Use the original Store error projection and first-message settlement route. | operation_outcome::rules::settlement_error_route
fn outcome_error(error: layer2_core::sandbox::store::SandboxStoreError) -> AgentOperationError {
    settlement_error(SettlementOrigin::FirstMessage, operation_store_error(error))
}
