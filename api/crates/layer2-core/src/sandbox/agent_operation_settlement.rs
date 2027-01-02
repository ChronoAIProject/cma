use cma_operation_runner::fenced_timeout::turn_delivery_publication::{
    turn_delivery_events, TurnDeliveryEvent,
};
use cma_operation_runner::fenced_timeout::turn_delivery_recovery::{
    turn_runtime_refusal, turn_settlement_attempt, TurnRuntimeRefusal, TurnRuntimeRefusalStep,
};
use cma_operation_runner::fenced_timeout::turn_delivery_rules::{
    turn_classify_send, turn_commit_candidate, turn_commit_frame, turn_delivery_finish,
    turn_delivery_step, turn_queued_delivery, turn_send_plan, TurnCandidateRefusal,
    TurnDeliveryCommit, TurnDeliveryFinish, TurnDeliveryRecord, TurnDeliveryStep,
    TurnDeliveryWrite, TurnFrameRefusal, TurnInputKind, TurnPreWriteRollback, TurnQueuedDelivery,
    TurnQueuedRecord, TurnQueuedState, TurnQueuedWrite, TurnRuntimeWrite, TurnSendResult,
    TurnWriter,
};
use layer3_adapter::{AdapterError, ConversationInput, ConversationSendOutcome};
use std::sync::Arc;

use crate::now_rfc3339;

use super::agent_operation::delivery_transition_error;
use super::agent_operation_dispatch::{operation_log, PreWriteRollback, PreparedAgentOperation};
use super::agent_operation_service::{operation_store_error, MAX_OPERATION_COMMIT_RETRIES};
use super::agent_settings_validation::{SettingsInputGuard, SettingsWrite};
use super::store::{AgentConversationMutation, AgentStore, SandboxMutationGuard};
use super::{
    Agent, AgentLogEntry, AgentLogKind, AgentOperationDelivery, AgentOperationError,
    AgentOperationFailure, AgentOperationReceipt, AgentOperationService, AgentStatus,
    QueuedMessageState, TypedFailure,
};

#[path = "agent_operation_prewrite.rs"]
mod prewrite;
use prewrite::append_pre_write_rollback;

enum SendClassification {
    SourceDeferred(String),
    Rejected(String),
    PreWrite(String),
    Confirmed,
    Ambiguous(String),
}

impl SendClassification {
    fn kind(&self) -> TurnSendResult {
        match self {
            Self::SourceDeferred(_) => TurnSendResult::SourceDeferred,
            Self::Rejected(_) => TurnSendResult::Rejected,
            Self::PreWrite(_) => TurnSendResult::PreWrite,
            Self::Confirmed => TurnSendResult::Confirmed,
            Self::Ambiguous(_) => TurnSendResult::Ambiguous,
        }
    }

    fn detail(&self) -> Option<&str> {
        match self {
            Self::SourceDeferred(detail)
            | Self::Rejected(detail)
            | Self::PreWrite(detail)
            | Self::Ambiguous(detail) => Some(detail),
            Self::Confirmed => None,
        }
    }
}

fn runtime_write(outcome: &ConversationSendOutcome) -> TurnRuntimeWrite {
    match outcome {
        ConversationSendOutcome::WriteConfirmed => TurnRuntimeWrite::Confirmed,
        ConversationSendOutcome::PreWriteFailure(AdapterError::Unsupported(_)) => {
            TurnRuntimeWrite::Unsupported
        }
        ConversationSendOutcome::PreWriteFailure(AdapterError::InputAuthorityUnavailable(_)) => {
            TurnRuntimeWrite::AuthorityUnavailable
        }
        ConversationSendOutcome::PreWriteFailure(_) => TurnRuntimeWrite::NotWritten,
        ConversationSendOutcome::Ambiguous(_) => TurnRuntimeWrite::Ambiguous,
    }
}

fn classify_send(kind: TurnInputKind, outcome: ConversationSendOutcome) -> SendClassification {
    match (turn_classify_send(kind, runtime_write(&outcome)), outcome) {
        (TurnSendResult::Confirmed, _) => SendClassification::Confirmed,
        (
            TurnSendResult::Rejected,
            ConversationSendOutcome::PreWriteFailure(AdapterError::Unsupported(detail)),
        ) => SendClassification::Rejected(detail),
        (
            TurnSendResult::SourceDeferred,
            ConversationSendOutcome::PreWriteFailure(AdapterError::InputAuthorityUnavailable(
                detail,
            )),
        ) => SendClassification::SourceDeferred(detail),
        (TurnSendResult::PreWrite, ConversationSendOutcome::PreWriteFailure(error)) => {
            SendClassification::PreWrite(error.to_string())
        }
        (TurnSendResult::Ambiguous, ConversationSendOutcome::Ambiguous(error)) => {
            SendClassification::Ambiguous(error.to_string())
        }
        _ => unreachable!("the send classification preserves the observation's payload"),
    }
}

fn input_kind(input: &ConversationInput) -> TurnInputKind {
    match input {
        ConversationInput::Configure { .. } => TurnInputKind::Configure,
        ConversationInput::RefreshContext { .. } => TurnInputKind::RefreshContext,
        _ => TurnInputKind::Other,
    }
}

fn retained_delivery(record: &super::AgentOperationRecord) -> TurnDeliveryRecord<'_> {
    use super::AgentOperationIntent;

    TurnDeliveryRecord {
        sequence: record.sequence,
        state: record.state.turn_delivery_state(),
        failure: record
            .failure
            .as_ref()
            .map(|failure| failure.detail.as_str()),
        input: match &record.intent {
            AgentOperationIntent::UpdateSettings { .. } => TurnInputKind::Configure,
            AgentOperationIntent::RefreshContext { .. } => TurnInputKind::RefreshContext,
            _ => TurnInputKind::Other,
        },
    }
}

impl AgentOperationService {
    pub(super) async fn dispatch_prepared(
        &self,
        prepared: PreparedAgentOperation,
    ) -> Result<AgentOperationReceipt, AgentOperationError> {
        self.dispatch_timed(prepared, None).await
    }

    pub(super) async fn dispatch_timed(
        &self,
        prepared: PreparedAgentOperation,
        timing: Option<&mut super::agent_io::InterruptTiming<'_>>,
    ) -> Result<AgentOperationReceipt, AgentOperationError> {
        self.dispatch_with_recovery(prepared, timing, None).await
    }

    // formal: blocked — Resolve the runtime, execute the selected guarded send once and settle its observation. | runtime and store I/O | turn_delivery_rules::turn_send_plan and turn_delivery_rules::turn_classify_send retain writer priority and send disposition. | sandbox::agent_operation_tests::command_driver_tests::diagnostics::claimed_interrupt_logs_once_after_cancel_without_ambient_input
    pub(super) async fn dispatch_with_recovery(
        &self,
        prepared: PreparedAgentOperation,
        mut timing: Option<&mut super::agent_io::InterruptTiming<'_>>,
        recovery: Option<&mut super::agent_runtime::ReconnectOnDrop>,
    ) -> Result<AgentOperationReceipt, AgentOperationError> {
        if let Some(timer) = timing.as_deref_mut() {
            timer.start_send();
        }
        let kind = input_kind(&prepared.input);
        let trace_configuration = |stage: &'static str| {
            if kind == TurnInputKind::Configure {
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
            Ok(connection) => {
                match connection
                    .capabilities
                    .require(prepared.required.iter().copied())
                {
                    Ok(()) => {
                        let plan = turn_send_plan(
                            kind,
                            self.funded_message.is_some(),
                            self.execution_authority.is_some(),
                            self.trigger_authority.is_some(),
                            recovery.is_some(),
                        );
                        if plan.remember_writer {
                            recovery
                                .expect("the plan observed a reconnect writer")
                                .writer = Some(connection.input.clone());
                        }
                        let outcome = self
                            .send_with_writer(&prepared, connection, plan.writer)
                            .await;
                        classify_send(kind, outcome)
                    }
                    Err(capability) => {
                        self.classify_runtime_refusal(format!(
                            "runtime capability changed before dispatch: {capability:?}"
                        ))
                        .await
                    }
                }
            }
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

    // formal: blocked — The runtime I/O port executes the selected writer once. | guarded runtime I/O | turn_delivery_rules::turn_send_plan selects the writer before this call. | sandbox::agent_operation_tests::command_driver_tests::diagnostics::claimed_interrupt_logs_once_after_cancel_without_ambient_input
    async fn send_with_writer(
        &self,
        prepared: &PreparedAgentOperation,
        connection: super::agent_runtime::AgentRuntimeConnection,
        writer: TurnWriter,
    ) -> ConversationSendOutcome {
        match writer {
            TurnWriter::Funded => self.send_funded(prepared).await,
            TurnWriter::ManagedContext => {
                connection
                    .input
                    .send_guarded(
                        prepared.input.clone(),
                        self.managed_context_input_guard(prepared),
                    )
                    .await
            }
            TurnWriter::Settings => {
                connection
                    .input
                    .send_guarded(
                        prepared.input.clone(),
                        Arc::new(SettingsInputGuard {
                            write: SettingsWrite::Request(self.settings_authority.clone()),
                            store: self.store.clone(),
                            target: prepared.target.clone(),
                            sequence: prepared.operation_sequence,
                        }),
                    )
                    .await
            }
            TurnWriter::Command => {
                connection
                    .input
                    .send_guarded(
                        prepared.input.clone(),
                        Arc::new(super::agent_io::execution_dispatch::CommandDispatchGuard {
                            authority: self
                                .execution_authority
                                .clone()
                                .expect("the plan observed command execution authority"),
                            target: prepared.target.clone(),
                            operation_sequence: prepared.operation_sequence,
                            turn_sequence: prepared.turn_sequence,
                        }),
                    )
                    .await
            }
            TurnWriter::Trigger => {
                connection
                    .input
                    .send_guarded(
                        prepared.input.clone(),
                        Arc::new(super::agent_io::execution_dispatch::TriggerDispatchGuard {
                            authority: self
                                .trigger_authority
                                .clone()
                                .expect("the plan observed Trigger execution authority"),
                            target: prepared.target.clone(),
                            operation_sequence: prepared.operation_sequence,
                            turn_sequence: prepared.turn_sequence,
                        }),
                    )
                    .await
            }
            TurnWriter::Direct => {
                connection
                    .input
                    .send_classified(prepared.input.clone())
                    .await
            }
        }
    }

    // formal: blocked — Read actual funding recovery only for the selected refusal. | funding I/O | turn_delivery_recovery::turn_runtime_refusal selects the read and classifies its result. | sandbox::agent_reads_tests::command_admission_tests::execution::funding::check_races::model_credit_runtime_resolution_failure_retires_unstarted_funding
    async fn classify_runtime_refusal(&self, detail: String) -> SendClassification {
        let refusal = TurnRuntimeRefusal::BeforeFunding {
            funded: self.funded_message.is_some(),
        };
        if turn_runtime_refusal(refusal) != TurnRuntimeRefusalStep::ReadFunding {
            return SendClassification::PreWrite(detail);
        }
        let outcome = self.resolve_failed_funded_send(detail).await;
        let readback = TurnRuntimeRefusal::FundedReadback(runtime_write(&outcome));
        match (turn_runtime_refusal(readback), outcome) {
            (TurnRuntimeRefusalStep::Confirmed, ConversationSendOutcome::WriteConfirmed) => {
                SendClassification::Confirmed
            }
            (TurnRuntimeRefusalStep::PreWrite, ConversationSendOutcome::PreWriteFailure(error)) => {
                SendClassification::PreWrite(error.to_string())
            }
            (TurnRuntimeRefusalStep::Ambiguous, ConversationSendOutcome::Ambiguous(error)) => {
                SendClassification::Ambiguous(error.to_string())
            }
            _ => unreachable!("the funding recovery step preserves the observation's payload"),
        }
    }

    // formal: blocked — Read the retained operation and commit the selected delivery, repeating only the read on Conflict. | store I/O, timestamp and typed validation | turn_delivery_step and turn_delivery_transition decide retained results and exact mutation refusal, turn_delivery_finish and turn_settlement_attempt bound retries, and turn_delivery_events orders the log, rollback and Trigger projection. | sandbox::agent_operation_tests::turn_control_cases::interrupt_rejects_a_same_sequence_runtime_lost_before_outcome_commit
    async fn settle_operation(
        &self,
        prepared: PreparedAgentOperation,
        classification: SendClassification,
    ) -> Result<AgentOperationReceipt, AgentOperationError> {
        let send = classification.kind();
        let detail = classification.detail().map(bounded_detail);
        let mut remaining = MAX_OPERATION_COMMIT_RETRIES;
        while let Some(next_attempt) = turn_settlement_attempt(remaining) {
            remaining = next_attempt;
            let current = AgentStore::get_agent(self.store.as_ref(), &prepared.target.agent_id)
                .await
                .map_err(outcome_store_error)?
                .ok_or(AgentOperationError::NotFound)?;
            let observed = current
                .conversation
                .operation
                .as_ref()
                .map(retained_delivery);
            let plan = match turn_delivery_step(prepared.operation_sequence, observed, send) {
                TurnDeliveryStep::FenceReplaced => {
                    return Err(AgentOperationError::OutcomeUnavailable(
                        "the durable dispatch fence was replaced".into(),
                    ));
                }
                TurnDeliveryStep::RetainedReceipt => {
                    return Ok(receipt(current, prepared.operation_sequence));
                }
                TurnDeliveryStep::RetainedAmbiguity(kept) => {
                    return Err(AgentOperationError::DeliveryAmbiguous {
                        operation_sequence: prepared.operation_sequence,
                        detail: kept.unwrap_or("delivery requires recovery").to_owned(),
                    });
                }
                TurnDeliveryStep::RetainedPreWrite(kept) => {
                    return Err(AgentOperationError::RuntimeUnavailable(
                        kept.unwrap_or("input was not written").to_owned(),
                    ));
                }
                TurnDeliveryStep::Publish(plan) => plan,
                TurnDeliveryStep::RefuseTransition { write, refusal } => {
                    settlement_failure(write, &classification, &now_rfc3339())?;
                    return Err(AgentOperationError::Corrupt(
                        delivery_transition_error(refusal).to_string(),
                    ));
                }
            };

            let at = now_rfc3339();
            let mut next = current.clone();
            let next_record = next
                .conversation
                .operation
                .as_mut()
                .expect("the matching operation was checked");
            let failure = settlement_failure(plan.operation, &classification, &at)?;
            let operation = match plan.operation {
                TurnDeliveryWrite::ConfirmWrite => next_record.mark_write_confirmed(at.clone()),
                TurnDeliveryWrite::ObserveExecution => {
                    next_record.mark_execution_observed(at.clone())
                }
                TurnDeliveryWrite::FailBeforeWrite => {
                    next_record.mark_pre_write_failed(failure.expect("pre-write failure was built"))
                }
                TurnDeliveryWrite::RequireRecovery => {
                    next_record.require_recovery(failure.expect("ambiguous failure was built"))
                }
            };
            operation.map_err(|error| AgentOperationError::Corrupt(error.to_string()))?;
            if plan.update_context {
                let super::AgentOperationIntent::RefreshContext { revision, .. } =
                    &next_record.intent
                else {
                    unreachable!("the publication plan selected the retained context refresh");
                };
                next.conversation.managed_guidance_revision = *revision;
                next.conversation.settings =
                    super::agent_managed_context::confirmed_settings(&current, &next_record.intent)
                        .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?;
            }
            settle_queued_message(&mut next, prepared.queued_message_sequence, plan.queued)?;
            let mut logs = Vec::new();
            for event in turn_delivery_events(plan.rollback).into_iter().flatten() {
                match event {
                    TurnDeliveryEvent::Operation => {
                        logs.push(operation_log(&next, prepared.operation_sequence)?);
                    }
                    TurnDeliveryEvent::Rollback(rollback) => {
                        let deferred = if rollback == TurnPreWriteRollback::DeferredSource {
                            self.execution_authority
                                .as_ref()
                                .and_then(|authority| authority.continuation_envelope())
                                .map(|envelope| {
                                    super::agent_io::continuation_retry::deferred_detail(
                                        envelope,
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
                    TurnDeliveryEvent::Trigger => {
                        super::agent_io::trigger::project_delivery(
                            &mut next,
                            prepared.operation_sequence,
                            &at,
                            &mut logs,
                        )?;
                    }
                }
            }
            let committed = self.commit_change(&current, next, logs, at).await;
            let outcome = match &committed {
                Ok(_) => TurnDeliveryCommit::Stored,
                Err(AgentOperationError::Conflict) => TurnDeliveryCommit::Conflict,
                Err(_) => TurnDeliveryCommit::Failed,
            };
            match turn_delivery_finish(outcome, send) {
                TurnDeliveryFinish::Reread => continue,
                TurnDeliveryFinish::Receipt => {
                    let (agent, _) = committed.expect("the plan observed a stored result");
                    return Ok(receipt(agent, prepared.operation_sequence));
                }
                TurnDeliveryFinish::InvalidRequest => {
                    return Err(AgentOperationError::InvalidRequest(
                        detail.expect("failure detail exists"),
                    ));
                }
                TurnDeliveryFinish::RuntimeUnavailable => {
                    return Err(AgentOperationError::RuntimeUnavailable(
                        detail.expect("failure detail exists"),
                    ));
                }
                TurnDeliveryFinish::Ambiguous => {
                    return Err(AgentOperationError::DeliveryAmbiguous {
                        operation_sequence: prepared.operation_sequence,
                        detail: detail.expect("failure detail exists"),
                    });
                }
                TurnDeliveryFinish::Failed => {
                    return Err(outcome_error(
                        committed.expect_err("the plan observed a failed commit"),
                    ));
                }
            }
        }
        Err(AgentOperationError::OutcomeUnavailable(
            "agent changed during every outcome commit attempt".into(),
        ))
    }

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

    async fn commit_guarded_change(
        &self,
        current: &Agent,
        mut next: Agent,
        logs: Vec<AgentLogKind>,
        at: String,
        admission_guard: Option<SandboxMutationGuard>,
    ) -> Result<(Agent, Vec<AgentLogEntry>), AgentOperationError> {
        let frame = turn_commit_frame(
            current.revision,
            next.revision,
            current.conversation.last_seq,
            u64::try_from(logs.len()).ok(),
        )
        .map_err(|refusal| {
            AgentOperationError::Corrupt(match refusal {
                TurnFrameRefusal::RevisionOverflow => "agent revision overflow".into(),
                TurnFrameRefusal::LogOverflow => "agent log overflow".into(),
            })
        })?;
        if let Some(revision) = frame.revision_update {
            next.revision = revision;
            next.updated_at = at.clone();
        }
        next.conversation.last_seq = frame.last_sequence;
        let runtime_generation = turn_commit_candidate(
            next.validate_conversation(),
            current.conversation.runtime_generation,
        )
        .map_err(|refusal| {
            AgentOperationError::Corrupt(match refusal {
                TurnCandidateRefusal::InvalidConversation(error) => error.to_string(),
                TurnCandidateRefusal::MissingGeneration => "runtime generation is absent".into(),
            })
        })?;
        let mutation = AgentConversationMutation {
            settings_fence: admission_guard
                .as_ref()
                .and(self.settings_authority.as_ref())
                .map(|authority| authority.fence()),
            command_claim: admission_guard.as_ref().and(self.command_claim.clone()),
            execution_fence: admission_guard
                .as_ref()
                .and(self.execution_authority.as_ref())
                .map(|authority| authority.fence()),
            trigger_execution_fence: admission_guard
                .as_ref()
                .and(self.trigger_authority.as_ref())
                .map(|authority| authority.fence()),
            admission_guard,
            expected_agent_revision: current.revision,
            expected_last_seq: current.conversation.last_seq,
            runtime_generation,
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

fn settle_queued_message(
    next: &mut Agent,
    sequence: Option<u64>,
    write: TurnQueuedWrite,
) -> Result<(), AgentOperationError> {
    if sequence.is_none() {
        return Ok(());
    }
    let messages = &mut next.conversation.queued_messages;
    let records: Vec<_> = messages
        .iter()
        .map(|message| TurnQueuedRecord {
            sequence: message.sequence,
            state: match message.state {
                QueuedMessageState::DispatchFenced => TurnQueuedState::Fenced,
                QueuedMessageState::RecoveryRequired => TurnQueuedState::RecoveryRequired,
                _ => TurnQueuedState::Other,
            },
        })
        .collect();
    let index = match turn_queued_delivery(sequence, &records, write) {
        TurnQueuedDelivery::Unbound => return Ok(()),
        TurnQueuedDelivery::Missing => {
            return Err(AgentOperationError::OutcomeUnavailable(
                "the queued message associated with the dispatch fence is absent".into(),
            ));
        }
        TurnQueuedDelivery::FenceReplaced => {
            return Err(AgentOperationError::OutcomeUnavailable(
                "the queued message dispatch fence was replaced".into(),
            ));
        }
        TurnQueuedDelivery::Apply(index) => index,
    };
    let message = &mut messages[index];
    let result = match write {
        TurnQueuedWrite::Deliver => message.mark_delivered(),
        TurnQueuedWrite::Retry => message.retry_after_pre_write_failure(),
        TurnQueuedWrite::Recover => message.require_recovery(),
    };
    result.map_err(|error| AgentOperationError::Corrupt(error.to_string()))
}

fn receipt(agent: Agent, operation_sequence: u64) -> AgentOperationReceipt {
    let (turn_sequence, delivery) = agent
        .conversation
        .operation
        .as_ref()
        .map(|record| (record.turn_sequence, record.state))
        .expect("a settled operation retains its record");
    AgentOperationReceipt {
        agent,
        operation_sequence,
        turn_sequence,
        delivery,
    }
}

fn settlement_failure(
    write: TurnDeliveryWrite,
    classification: &SendClassification,
    at: &str,
) -> Result<Option<AgentOperationFailure>, AgentOperationError> {
    let code = match write {
        TurnDeliveryWrite::FailBeforeWrite => "input_not_written",
        TurnDeliveryWrite::RequireRecovery => "input_write_ambiguous",
        TurnDeliveryWrite::ConfirmWrite | TurnDeliveryWrite::ObserveExecution => return Ok(None),
    };
    operation_failure(
        code,
        classification.detail().expect("failure detail exists"),
        at,
    )
    .map(Some)
}

fn operation_failure(
    code: &str,
    detail: &str,
    at: &str,
) -> Result<AgentOperationFailure, AgentOperationError> {
    AgentOperationFailure::new(code, bounded_detail(detail), at)
        .map_err(|error| AgentOperationError::Corrupt(error.to_string()))
}

fn bounded_detail(value: &str) -> String {
    let mut value = value.to_owned();
    if value.len() <= 4 * 1024 {
        return value;
    }
    let mut end = 4 * 1024;
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    value.truncate(end);
    value
}

fn outcome_store_error(error: super::store::SandboxStoreError) -> AgentOperationError {
    outcome_error(operation_store_error(error))
}

fn outcome_error(error: AgentOperationError) -> AgentOperationError {
    match error {
        AgentOperationError::NotFound => AgentOperationError::NotFound,
        AgentOperationError::Corrupt(detail) => AgentOperationError::Corrupt(detail),
        AgentOperationError::LogCapacityExceeded => AgentOperationError::LogCapacityExceeded,
        other => AgentOperationError::OutcomeUnavailable(other.to_string()),
    }
}
