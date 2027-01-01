use layer2_core::sandbox::{
    AgentRuntimeInput as ConversationInput, AgentRuntimeInputError as AdapterError,
    AgentRuntimeSendOutcome as ConversationSendOutcome,
};
use std::sync::Arc;

use layer2_core::now_rfc3339;
use crate::operation_commit::rules::{
    operation_fences, operation_last_sequence, operation_revision, OperationFences, Revision,
};

use crate::operation_outcome::rules::{
    classify_adapter_reply, dispatch_writer, durable_outcome, operation_failure_detail,
    reconnect_after_dispatch, retain_reconnect_writer, runtime_refusal, settlement_effect,
    settled_receipt_fields, settlement_error_route, settlement_plan, AdapterReply, DispatchCompletion, DispatchWriter,
    ObservedSettlementError, Outcome, Rollback,
    RuntimeRefusal, SendClassification, SendDetail, SettledFailure, SettlementEffect,
    SettlementIntent, SettlementOrigin, StoredOutcome, WriteReply, WriterInput,
};
use crate::operation_queue::rules::{queue_settlement, Item, QueueSettlement};

use super::agent_operation_dispatch::{operation_log, PreWriteRollback, PreparedAgentOperation};
use super::agent_operation_service::{operation_store_error, MAX_OPERATION_COMMIT_RETRIES};
use layer2_core::sandbox::agent_io::{command_dispatch_guard, trigger_dispatch_guard, InterruptTiming};
use layer2_core::sandbox::{
    confirmed_settings, settings_request_input_guard, settings_restore_input_guard, ReconnectOnDrop,
};
use layer2_core::sandbox::store::{AgentConversationMutation, AgentStore, SandboxMutationGuard};
use super::{
    Agent, AgentLogEntry, AgentLogKind, AgentOperationError,
    AgentOperationFailure, AgentOperationReceipt, AgentOperationService, AgentStatus, TypedFailure,
};

#[path = "agent_operation_prewrite.rs"]
mod prewrite;
use prewrite::append_pre_write_rollback;

impl AgentOperationService {
    // formal: no decision — Send the original settings using the same lower guard and return the writer result.
    pub(crate) async fn send_settings_restore(
        &self,
        input: &super::AgentRuntimeInputSender,
        owner: &Arc<layer2_core::agent_ownership::Authority>,
        target: &super::AgentRuntimeTarget,
        sequence: u64,
        settings: &super::AgentSettings,
    ) -> ConversationSendOutcome {
        let guard = settings_restore_input_guard(
            Arc::clone(owner),
            settings.clone(),
            self.store.clone(),
            target.clone(),
            sequence,
        );
        input.send_guarded(settings.runtime_input(), Arc::new(guard)).await
    }

    // formal: core — Send the prepared operation through the shared writer without Interrupt timing. | operation_outcome::rules::classify_adapter_reply
    pub(super) async fn dispatch_prepared(
        &self,
        prepared: PreparedAgentOperation,
    ) -> Result<AgentOperationReceipt, AgentOperationError> {
        self.dispatch_timed(prepared, None).await
    }

    // formal: core — Pass the original timing into the same writer and reply classification. | operation_outcome::rules::classify_adapter_reply
    pub(super) async fn dispatch_timed(
        &self,
        prepared: PreparedAgentOperation,
        timing: Option<&mut InterruptTiming<'_>>,
    ) -> Result<AgentOperationReceipt, AgentOperationError> {
        self.dispatch_with_recovery(prepared, timing, None).await
    }

    // formal: core — Use the checked writer for the original scope, then classify its exact transport reply. | operation_outcome::rules::classify_adapter_reply
    pub(super) async fn dispatch_with_recovery(
        &self,
        prepared: PreparedAgentOperation,
        mut timing: Option<&mut InterruptTiming<'_>>,
        recovery: Option<&mut ReconnectOnDrop>,
    ) -> Result<AgentOperationReceipt, AgentOperationError> {
        if let Some(timer) = timing.as_deref_mut() {
            timer.start_send();
        }
        let input = match prepared.input {
            ConversationInput::Configure { .. } => WriterInput::Configure,
            ConversationInput::RefreshContext { .. } => WriterInput::RefreshContext,
            _ => WriterInput::Other,
        };
        let trace_configuration = |stage: &'static str| {
            if matches!(input, WriterInput::Configure) {
                use sha2::{Digest, Sha256};
                tracing::debug!(
                    target: "layer2_core::sandbox::settings_dispatch",
                    parent: None,
                    agent_sha256 = %format_args!("{:x}", Sha256::digest(prepared.target.agent_id.as_str())),
                    sequence = prepared.operation_sequence,
                    stage,
                    "agent configuration dispatch"
                );
            }
        };
        trace_configuration("started");
        let classification = match self.runtimes.resolve(&prepared.target).await {
            Ok(connection) => match connection
                .capabilities
                .require(prepared.required.iter().copied())
            {
                Ok(()) => {
                    if let Some(recovery) = recovery {
                        if retain_reconnect_writer(input) {
                            recovery.retain_writer(connection.input.clone());
                        }
                    }
                    let writer = dispatch_writer(
                        input,
                        self.funded_message.is_some(),
                        self.execution_authority.as_ref(),
                        self.trigger_authority.as_ref(),
                    );
                    let outcome = match writer {
                        DispatchWriter::Funded => self.send_funded(&prepared).await,
                        DispatchWriter::ManagedContext => connection
                            .input
                            .send_guarded(
                                prepared.input.clone(),
                                self.managed_context_input_guard(&prepared),
                            )
                            .await,
                        DispatchWriter::Settings => connection
                            .input
                            .send_guarded(
                                prepared.input.clone(),
                                Arc::new(settings_request_input_guard(
                                    self.settings_authority.clone(),
                                    self.store.clone(),
                                    prepared.target.clone(),
                                    prepared.operation_sequence,
                                )),
                            )
                            .await,
                        DispatchWriter::Command(authority) => connection
                            .input
                            .send_guarded(
                                prepared.input.clone(),
                                Arc::new(command_dispatch_guard(
                                    authority.clone(),
                                    prepared.target.clone(),
                                    prepared.operation_sequence,
                                    prepared.turn_sequence,
                                )),
                            )
                            .await,
                        DispatchWriter::Trigger(authority) => connection
                            .input
                            .send_guarded(
                                prepared.input.clone(),
                                Arc::new(trigger_dispatch_guard(
                                    authority.clone(),
                                    prepared.target.clone(),
                                    prepared.operation_sequence,
                                    prepared.turn_sequence,
                                )),
                            )
                            .await,
                        DispatchWriter::Default => connection
                            .input
                            .send_classified(prepared.input.clone())
                            .await,
                    };
                    let reply = match outcome {
                        ConversationSendOutcome::PreWriteFailure(AdapterError::Unsupported(detail)) =>
                            AdapterReply::Unsupported(detail),
                        ConversationSendOutcome::PreWriteFailure(AdapterError::InputAuthorityUnavailable(detail)) =>
                            AdapterReply::AuthorityUnavailable(detail),
                        ConversationSendOutcome::PreWriteFailure(error) => AdapterReply::PreWrite(error),
                        ConversationSendOutcome::WriteConfirmed => AdapterReply::Confirmed,
                        ConversationSendOutcome::Ambiguous(error) => AdapterReply::Ambiguous(error),
                    };
                    format_send_detail(input, reply)
                }
                Err(capability) => {
                    self.classify_runtime_refusal(format!(
                        "runtime capability changed before dispatch: {capability:?}"
                    ))
                    .await
                }
            },
            Err(error) => self.classify_runtime_refusal(error.to_string()).await,
        };
        if matches!(classification, SendClassification::Confirmed) {
            trace_configuration("confirmed");
        }
        if let Some(timer) = timing.as_deref_mut() {
            timer.start_settlement();
        }
        let result = self.settle_operation(prepared, classification).await;
        if let Some(timer) = timing {
            timer.finish(result.is_ok());
        }
        result
    }

    // formal: core — Resolve attached funding on a runtime refusal or return its exact local failure. | operation_outcome::rules::runtime_refusal
    async fn classify_runtime_refusal(&self, detail: String) -> SendClassification<String> {
        let refusal = runtime_refusal(self.funded_message.is_some(), detail);
        let reply = match refusal {
            RuntimeRefusal::PreWrite(detail) => return SendClassification::PreWrite(detail),
            RuntimeRefusal::ResolveFunded(detail) => {
                match self.resolve_failed_funded_send(detail).await {
                    ConversationSendOutcome::WriteConfirmed => AdapterReply::Confirmed,
                    ConversationSendOutcome::PreWriteFailure(error) => AdapterReply::PreWrite(error),
                    ConversationSendOutcome::Ambiguous(error) => AdapterReply::Ambiguous(error),
                }
            }
        };
        format_send_detail(WriterInput::Other, reply)
    }

    // formal: core — Apply a reply only to the original durable sequence, preserving its rollback and final response. | operation_outcome::rules::settlement_plan
    async fn settle_operation(
        &self,
        prepared: PreparedAgentOperation,
        classification: SendClassification<String>,
    ) -> Result<AgentOperationReceipt, AgentOperationError> {
        let plan = settlement_plan(&classification);
        let detail = plan.detail.map(String::as_str).map(operation_failure_detail);
        let reply = plan.reply;
        for _ in 0..MAX_OPERATION_COMMIT_RETRIES {
            let current = AgentStore::get_agent(self.store.as_ref(), &prepared.target.agent_id)
                .await
                .map_err(outcome_store_error)?
                .ok_or(AgentOperationError::NotFound)?;
            let stored = current.conversation.operation.as_ref().map(|record| StoredOutcome {
                sequence: record.sequence,
                delivery: record.state,
                detail: record.failure.as_ref().map(|failure| failure.detail.as_str()),
            });
            match durable_outcome(prepared.operation_sequence, stored, reply) {
                Outcome::Replaced => return Err(AgentOperationError::OutcomeUnavailable(
                    "the durable dispatch fence was replaced".into(),
                )),
                Outcome::AlreadyWritten => return Ok(receipt(current, prepared.operation_sequence)),
                Outcome::Recovering(detail) => return Err(AgentOperationError::DeliveryAmbiguous {
                    operation_sequence: prepared.operation_sequence,
                    detail: detail.unwrap_or("delivery requires recovery").into(),
                }),
                Outcome::Unwritten(detail) => return Err(AgentOperationError::RuntimeUnavailable(
                    detail.unwrap_or("input was not written").into(),
                )),
                Outcome::ApplyReply => {}
            }

            let at = now_rfc3339();
            let mut next = current.clone();
            let next_record = next
                .conversation
                .operation
                .as_mut()
                .expect("the matching operation was checked");
            let intent = match &next_record.intent {
                super::AgentOperationIntent::UpdateSettings { .. } => SettlementIntent::Settings,
                super::AgentOperationIntent::RefreshContext { revision, .. } => {
                    SettlementIntent::ManagedContext(*revision)
                }
                _ => SettlementIntent::Other,
            };
            match settlement_effect(&classification, intent) {
                SettlementEffect::ConfirmWrite => next_record
                    .mark_write_confirmed(at.clone())
                    .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?,
                SettlementEffect::ObserveSettings => next_record
                    .mark_execution_observed(at.clone())
                    .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?,
                SettlementEffect::ObserveContext(revision) => {
                    next_record
                        .mark_execution_observed(at.clone())
                        .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?;
                    next.conversation.managed_guidance_revision = revision;
                    next.conversation.settings = confirmed_settings(
                        &current,
                        &next_record.intent,
                    )
                    .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?;
                }
                SettlementEffect::FailBeforeWrite(detail) => next_record
                    .mark_pre_write_failed(operation_failure("input_not_written", detail, &at)?)
                    .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?,
                SettlementEffect::RequireRecovery(detail) => next_record
                    .require_recovery(operation_failure("input_write_ambiguous", detail, &at)?)
                    .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?,
            }
            settle_queued_message(&mut next, &prepared, reply)?;
            let mut logs = vec![operation_log(&next, prepared.operation_sequence)?];
            if !matches!(plan.rollback, Rollback::None) {
                let deferred = if matches!(plan.rollback, Rollback::Deferred) {
                    self.execution_authority
                        .as_ref()
                        .and_then(|authority| {
                            authority.deferred_rollback_detail(
                                prepared.operation_sequence,
                                prepared.turn_sequence,
                            )
                        })
                } else {
                    None
                };
                append_pre_write_rollback(
                    &current, &mut next, &prepared, &at, &mut logs, deferred,
                )?;
            }
            super::agent_io::trigger::project_delivery(
                &mut next,
                prepared.operation_sequence,
                &at,
                &mut logs,
            )?;
            match self.commit_change(&current, next, logs, at).await {
                Ok((agent, _)) => {
                    return match plan.result {
                        Ok(()) => Ok(receipt(agent, prepared.operation_sequence)),
                        Err(SettledFailure::InvalidRequest) => {
                            Err(AgentOperationError::InvalidRequest(
                                detail.clone().expect("failure detail exists"),
                            ))
                        }
                        Err(SettledFailure::Unavailable) => {
                            Err(AgentOperationError::RuntimeUnavailable(
                                detail.clone().expect("failure detail exists"),
                            ))
                        }
                        Err(SettledFailure::Ambiguous) => {
                            Err(AgentOperationError::DeliveryAmbiguous {
                                operation_sequence: prepared.operation_sequence,
                                detail: detail.clone().expect("failure detail exists"),
                            })
                        }
                    };
                }
                Err(AgentOperationError::Conflict) => continue,
                Err(error) => return Err(settlement_error(SettlementOrigin::Operation, error)),
            }
        }
        Err(AgentOperationError::OutcomeUnavailable(
            "agent changed during every outcome commit attempt".into(),
        ))
    }

    // formal: core — Keep the ordinary Store write free of an admission guard. | operation_commit::rules::operation_fences
    pub(super) async fn commit_change(
        &self,
        current: &Agent,
        next: Agent,
        logs: Vec<AgentLogKind>,
        at: String,
    ) -> Result<(Agent, Vec<AgentLogEntry>), AgentOperationError> {
        self.commit_guarded_change(current, next, logs, at, None)
            .await
    }

    // formal: core — Pass the original admission guard into the shared Store write. | operation_commit::rules::operation_fences
    pub(super) async fn commit_admission(
        &self,
        current: &Agent,
        next: Agent,
        logs: Vec<AgentLogKind>,
        at: String,
        guard: SandboxMutationGuard,
    ) -> Result<(Agent, Vec<AgentLogEntry>), AgentOperationError> {
        self.commit_guarded_change(current, next, logs, at, Some(guard))
            .await
    }

    // formal: core — Preserve original revision, sequence and admission witness before the exact store write. | operation_commit::rules::operation_fences
    async fn commit_guarded_change(
        &self,
        current: &Agent,
        mut next: Agent,
        logs: Vec<AgentLogKind>,
        at: String,
        admission_guard: Option<SandboxMutationGuard>,
    ) -> Result<(Agent, Vec<AgentLogEntry>), AgentOperationError> {
        match operation_revision(current.revision, next.revision) {
            Revision::Advance(revision) => {
                next.revision = revision;
                next.updated_at = at.clone();
            }
            Revision::Preserve(_) => {}
            Revision::Overflow => {
                return Err(AgentOperationError::Corrupt(
                    "agent revision overflow".into(),
                ));
            }
        }
        next.conversation.last_seq =
            operation_last_sequence(current.conversation.last_seq, logs.len())
                .ok_or_else(|| AgentOperationError::Corrupt("agent log overflow".into()))?;
        next.validate_conversation()
            .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?;
        let fences = operation_fences(
            admission_guard.as_ref(),
            OperationFences {
                settings: self.settings_authority.as_ref(),
                command: self.command_claim.as_ref(),
                execution: self.execution_authority.as_ref(),
                trigger: self.trigger_authority.as_ref(),
            },
        );
        let mutation = AgentConversationMutation {
            settings_fence: fences.settings.map(|authority| authority.fence()),
            command_claim: fences.command.cloned(),
            execution_fence: fences.execution.map(|authority| authority.fence()),
            trigger_execution_fence: fences.trigger.map(|authority| authority.fence()),
            admission_guard,
            expected_agent_revision: current.revision,
            expected_last_seq: current.conversation.last_seq,
            runtime_generation: current.conversation.runtime_generation.ok_or_else(|| {
                AgentOperationError::Corrupt("runtime generation is absent".into())
            })?,
            agent: next.clone(),
            appended_at: at,
            agent_logs: logs,
        };
        let appended = self
            .store
            .commit_agent_conversation(mutation)
            .await
            .map_err(operation_store_error)?;
        Ok((next, appended))
    }
}

// formal: core — Retain writer recovery only for the two uncertain dispatch outcomes. | operation_outcome::rules::reconnect_after_dispatch
pub(super) fn should_reconnect_after_dispatch(
    outcome: &Result<AgentOperationReceipt, AgentOperationError>,
) -> bool {
    let completion = match outcome {
        Ok(_) => DispatchCompletion::Complete,
        Err(AgentOperationError::DeliveryAmbiguous { .. }) => DispatchCompletion::DeliveryAmbiguous,
        Err(AgentOperationError::OutcomeUnavailable(_)) => DispatchCompletion::OutcomeUnavailable,
        Err(_) => DispatchCompletion::Failed,
    };
    reconnect_after_dispatch(completion)
}

// formal: core — Render each checked adapter outcome with its original error format. | operation_outcome::rules::classify_adapter_reply
fn format_send_detail(
    input: WriterInput,
    reply: AdapterReply<String, AdapterError>,
) -> SendClassification<String> {
    let render = |detail: SendDetail<String, AdapterError>| match detail {
        SendDetail::Message(detail) => detail,
        SendDetail::Unsupported(detail) => AdapterError::Unsupported(detail).to_string(),
        SendDetail::Adapter(error) => error.to_string(),
    };
    match classify_adapter_reply(input, reply) {
        SendClassification::SourceDeferred(detail) => SendClassification::SourceDeferred(render(detail)),
        SendClassification::Rejected(detail) => SendClassification::Rejected(render(detail)),
        SendClassification::PreWrite(detail) => SendClassification::PreWrite(render(detail)),
        SendClassification::Confirmed => SendClassification::Confirmed,
        SendClassification::Ambiguous(detail) => SendClassification::Ambiguous(render(detail)),
    }
}

// formal: core — Apply the checked settlement to the exact queue row bound to the operation. | operation_queue::rules::queue_settlement
fn settle_queued_message(
    next: &mut Agent,
    prepared: &PreparedAgentOperation,
    reply: WriteReply,
) -> Result<(), AgentOperationError> {
    let items: Vec<_> = next.conversation.queued_messages.iter().map(|item| Item {
        sequence: item.sequence,
        state: item.state,
        payload: item.payload_sha256.as_str(),
        fenced_at: item.dispatch_fenced_at.as_deref(),
    }).collect();
    let result = match queue_settlement(&items, prepared.queued_message_sequence, reply) {
        QueueSettlement::Skip => return Ok(()),
        QueueSettlement::Missing => return Err(AgentOperationError::OutcomeUnavailable(
            "the queued message associated with the dispatch fence is absent".into(),
        )),
        QueueSettlement::Replaced => return Err(AgentOperationError::OutcomeUnavailable(
            "the queued message dispatch fence was replaced".into(),
        )),
        QueueSettlement::Deliver(index) => next.conversation.queued_messages[index].mark_delivered(),
        QueueSettlement::Retry(index) => next.conversation.queued_messages[index].retry_after_pre_write_failure(),
        QueueSettlement::Recover(index) => next.conversation.queued_messages[index].require_recovery(),
    };
    result.map_err(|error| AgentOperationError::Corrupt(error.to_string()))
}

// formal: core — Project the exact receipt coordinates from the Agent returned by readback or commit. | operation_outcome::rules::settled_receipt_fields
fn receipt(agent: Agent, operation_sequence: u64) -> AgentOperationReceipt {
    let retained = agent
        .conversation
        .operation
        .as_ref()
        .map(|record| (record.turn_sequence, record.state));
    let (operation_sequence, turn_sequence, delivery) =
        settled_receipt_fields(operation_sequence, retained)
            .expect("a settled operation retains its record");
    AgentOperationReceipt {
        agent,
        operation_sequence,
        turn_sequence,
        delivery,
    }
}

// formal: core — Bound the original detail before constructing the existing failure record. | operation_outcome::rules::operation_failure_detail
fn operation_failure(
    code: &str,
    detail: &str,
    at: &str,
) -> Result<AgentOperationFailure, AgentOperationError> {
    AgentOperationFailure::new(code, operation_failure_detail(detail), at)
        .map_err(|error| AgentOperationError::Corrupt(error.to_string()))
}

// formal: core — Use the original Store error projection and operation settlement route. | operation_outcome::rules::settlement_error_route
fn outcome_store_error(error: layer2_core::sandbox::store::SandboxStoreError) -> AgentOperationError {
    settlement_error(SettlementOrigin::Operation, operation_store_error(error))
}

// formal: core — Retain the exact error or report its unchanged text as unavailable. | operation_outcome::rules::settlement_error_route
pub(super) fn settlement_error(
    origin: SettlementOrigin,
    error: AgentOperationError,
) -> AgentOperationError {
    let observed = match error {
        AgentOperationError::NotFound | AgentOperationError::Corrupt(_) => {
            ObservedSettlementError::MissingOrCorrupt(error)
        }
        AgentOperationError::LogCapacityExceeded => ObservedSettlementError::LogCapacity(error),
        _ => ObservedSettlementError::Other(error),
    };
    match settlement_error_route(origin, observed) {
        Ok(error) => error,
        Err(error) => AgentOperationError::OutcomeUnavailable(error.to_string()),
    }
}
