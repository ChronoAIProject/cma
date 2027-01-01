//! One-time managed context refresh. User work always takes precedence.
use super::agent_operation_dispatch::{
    new_operation, next_sequence, operation_log, runtime_target, PreWriteRollback,
    PreparedAgentOperation,
};
use super::agent_operation_service::MAX_OPERATION_COMMIT_RETRIES;
use super::agent_operation_settlement::should_reconnect_after_dispatch;
use super::agent_settings_recovery::{binding, setting_fields};
use super::{
    Agent, AgentOperationError, AgentOperationIntent, AgentOperationRecord, AgentOperationService,
    AgentRuntimeInputSender, AgentRuntimeTarget,
};
use layer2_core::{
    agent_ownership::{execution_authority, Authority},
    now_rfc3339, seconds_from_rfc3339, AgentId, RuntimeCapability,
};
use layer2_core::sandbox::agent_live_skills::{idle, idle_except_current_operation};
use layer2_core::sandbox::retained_operation_recovery::{
    retained_recovery, RecoveryAction, ReplayEvidence,
};
use layer2_core::sandbox::{confirmed_settings, ReconnectOnDrop};
use layer2_core::sandbox::{
    AgentRuntimeInput as ConversationInput, AgentRuntimeInputError as AdapterError,
    AgentRuntimeInputGuard as ConversationInputGuard,
    AgentRuntimeSendOutcome as ConversationSendOutcome,
    AgentRuntimeTransportAuthority as TransportAuthority,
};
use std::sync::Arc;

use crate::managed_refresh::rules::{
    guidance as valid_guidance, refresh_commit, refresh_cooldown, refresh_failure, refresh_guard,
    refresh_guidance, refresh_parent, refresh_preflight, refresh_receipt, refresh_replay_authorized,
    refresh_replay_reply, refresh_replay_revision, refresh_settings_ready, refresh_source,
    project_retained_refresh, refresh_write_request, RefreshAdmission, RefreshCommit, RefreshGuardActivity,
    RefreshReplayActivity, RefreshReplayDisposition, RefreshReplayIntent, RefreshReplayRecord,
    RefreshReplayReply, RefreshRequest, RefreshSource, RetainedRefresh,
};
use crate::operation_authority::rules::operation_agent_identity;
use crate::settings_replay::rules::replay_runtime;

impl AgentOperationService {
    // formal: no decision — Capture the same store, writer target and operation sequence.
    pub(super) fn managed_context_input_guard(
        &self,
        prepared: &PreparedAgentOperation,
    ) -> std::sync::Arc<dyn ConversationInputGuard> {
        std::sync::Arc::new(RefreshInputGuard {
            store: self.store.clone(),
            target: prepared.target.clone(),
            sequence: prepared.operation_sequence,
        })
    }

    /// Internal maintenance: admit only at a settled boundary, with the same
    /// parent/write fences used for owner settings. No synthetic owner message.
    // formal: no decision — Forward the supplied refresh with its original absent service origin.
    pub async fn refresh_managed_context(
        &self,
        id: &AgentId,
        revision: u64,
        guidance: &str,
        previous_guidance: &[String],
    ) -> Result<bool, AgentOperationError> {
        self.refresh_managed_context_at_origin(id, revision, guidance, previous_guidance, None)
            .await
    }

    // formal: core — Dispatch only the checked refresh after settled activity, valid settings and durable admission. | managed_refresh::rules::refresh_commit
    pub async fn refresh_managed_context_at_origin(
        &self,
        id: &AgentId,
        revision: u64,
        guidance: &str,
        previous_guidance: &[String],
        service_origin: Option<&str>,
    ) -> Result<bool, AgentOperationError> {
        if !valid_guidance(Some(revision), guidance.as_bytes(), previous_guidance) {
            return Err(AgentOperationError::InvalidRequest(
                "invalid managed context revision".into(),
            ));
        }
        for _ in 0..MAX_OPERATION_COMMIT_RETRIES {
            let current = self.read_operation_agent(id).await?;
            let settled = current.conversation.managed_guidance_revision;
            if !refresh_preflight(settled, revision, idle(&current)) {
                return Ok(false);
            }
            let guidance = refresh_guidance(
                self.instruction_policy.pinned_managed_guidance(&current),
                guidance,
            );
            if !valid_guidance(None, guidance.as_bytes(), &[]) {
                return Err(AgentOperationError::InvalidRequest(
                    "invalid pinned managed context guidance".into(),
                ));
            }
            if let Some(operation) = current.conversation.operation.as_ref() {
                let previous = match operation.intent {
                    AgentOperationIntent::RefreshContext { revision, .. } => Some(revision),
                    _ => None,
                };
                if refresh_failure(revision, previous, operation.state) {
                    let failed_at = operation
                        .failed_at
                        .as_deref()
                        .and_then(seconds_from_rfc3339);
                    let observed_at = seconds_from_rfc3339(&now_rfc3339());
                    if refresh_cooldown(failed_at.zip(observed_at)) {
                        return Ok(false);
                    }
                }
            }
            // Retained profiles without an exact selected model wait for an
            // owner configuration; maintenance must never guess or change it.
            let settings = current.settings();
            if !refresh_settings_ready(settings.validate()) {
                return Ok(false);
            }
            let (parent, queues) = self.parent_admission(&current, None).await?;
            let Some(parent) = refresh_parent(parent, queues) else {
                return Ok(false);
            };
            let target = runtime_target(&current)?;
            let required = vec![RuntimeCapability::Conversation];
            self.require_runtime(&target, &required).await?;
            let at = now_rfc3339();
            let sequence = next_sequence(current.conversation.last_seq)?;
            let connection = self
                .runtimes
                .resolve(&target)
                .await
                .map_err(|error| AgentOperationError::RuntimeUnavailable(error.to_string()))?;
            let source = refresh_source(service_origin);
            let receipt = match source {
                RefreshSource::Context => connection.input.managed_context_receipt(sequence).await,
                RefreshSource::Transport(_) => {
                    connection.input.managed_transport_receipt(sequence).await
                }
            };
            let Some((readiness_receipt, service_origin)) = refresh_receipt(source, receipt) else {
                return Ok(false);
            };
            let intent = AgentOperationIntent::RefreshContext {
                service_origin: service_origin.map(str::to_owned),
                revision,
                readiness_receipt,
                guidance: guidance.into(),
                previous_guidance: previous_guidance.to_vec(),
                settings,
                working_directory: current
                    .conversation
                    .observations
                    .metadata
                    .working_directory
                    .clone(),
            };
            if !refresh_settings_ready(confirmed_settings(&current, &intent)) {
                return Ok(false);
            }
            let input = refresh_input(&intent, sequence).expect("refresh intent");
            let mut next = current.clone();
            next.conversation.operation =
                Some(new_operation(sequence, &target, sequence, intent, &at)?);
            let logs = vec![operation_log(&next, sequence)?];
            let admitted = match self.commit_admission(&current, next, logs, at, parent).await {
                Ok(_) => Ok(()),
                Err(AgentOperationError::Conflict) => Err(RefreshAdmission::Conflict),
                Err(error) => Err(RefreshAdmission::Refused(error)),
            };
            match refresh_commit(admitted) {
                RefreshCommit::Dispatch => {
                    let mut recovery = ReconnectOnDrop::new(self.runtimes.clone(), target.clone());
                    // Cancellation before dispatch may retire the writer that
                    // supplied the receipt. Dispatch pins the actual sender.
                    recovery.retain_writer(connection.input);
                    let result = self
                        .dispatch_with_recovery(
                            PreparedAgentOperation {
                                target,
                                operation_sequence: sequence,
                                turn_sequence: sequence,
                                required,
                                input,
                                rollback: PreWriteRollback::None,
                                queued_message_sequence: None,
                            },
                            None,
                            Some(&mut recovery),
                        )
                        .await;
                    recovery.set_armed(should_reconnect_after_dispatch(&result));
                    return result.map(|_| true);
                }
                RefreshCommit::Retry => continue,
                RefreshCommit::Return(error) => return Err(error),
            }
        }
        Err(AgentOperationError::Conflict)
    }

    /// Recover the exact refresh on a verified replacement writer, before publication.
    // formal: core — Preserve the original writer result and retire only an exact identity conflict. | managed_refresh::rules::refresh_replay_reply
    pub async fn restore_pending_managed_context(
        &self,
        observed: &Agent,
        input: &AgentRuntimeInputSender,
    ) -> Result<Agent, AgentOperationError> {
        let operation = observed
            .managed_context_for_replay()
            .ok_or(AgentOperationError::Conflict)?;
        let target = runtime_target(observed)?;
        let owner = execution_authority().ok_or(AgentOperationError::StaleWorkAuthority)?;
        if !operation_agent_identity(target.agent_id.as_str(), owner.token.agent_id.as_str())
            || !owner.is_current()
        {
            return Err(AgentOperationError::StaleWorkAuthority);
        }
        let guard = ContextReplayGuard {
            store: self.store.clone(),
            owner: owner.clone(),
            target: target.clone(),
            operation: operation.clone(),
        };
        let input_value = refresh_input(&operation.intent, operation.sequence)
            .ok_or(AgentOperationError::Conflict)?;
        let observed = match input.send_guarded(input_value, Arc::new(guard)).await {
            ConversationSendOutcome::WriteConfirmed => RefreshReplayReply::Confirmed,
            ConversationSendOutcome::PreWriteFailure(AdapterError::OperationIdentityConflict(
                _,
            )) => RefreshReplayReply::IdentityChanged,
            ConversationSendOutcome::PreWriteFailure(error)
            | ConversationSendOutcome::Ambiguous(error) => RefreshReplayReply::Failed(error),
        };
        let disposition = refresh_replay_reply(observed)
            .map_err(|error| AgentOperationError::RuntimeUnavailable(error.to_string()))?;
        let evidence = match disposition {
            RefreshReplayDisposition::Confirm => ReplayEvidence::ExactReceipt,
            RefreshReplayDisposition::Retire => ReplayEvidence::ContextIdentityChanged,
        };
        owner
            .check()
            .await
            .map_err(|_| AgentOperationError::StaleWorkAuthority)?;
        let settled = self
            .settle_managed_context_replayed(&target, operation.sequence, evidence, |current| {
                context_replay_matches(owner.is_current(), current, operation)
            })
            .await?;
        if disposition == RefreshReplayDisposition::Retire {
            // The restricted writer was opened for the retired sequence.
            return Err(AgentOperationError::RuntimeUnavailable(
                "retired context recovery requires a fresh attachment".into(),
            ));
        }
        Ok(settled)
    }

    // formal: core — Settle only the original runtime and retained refresh sequence. | managed_refresh::rules::refresh_replay_revision
    async fn settle_managed_context_replayed(
        &self,
        target: &AgentRuntimeTarget,
        sequence: u64,
        evidence: ReplayEvidence,
        authorized: impl Fn(&Agent) -> bool,
    ) -> Result<Agent, AgentOperationError> {
        for _ in 0..MAX_OPERATION_COMMIT_RETRIES {
            let current = self.read_operation_agent(&target.agent_id).await?;
            let at = now_rfc3339();
            if !authorized(&current)
                || !replay_runtime(binding(target), binding(&runtime_target(&current)?))
            {
                return Err(AgentOperationError::StaleWorkAuthority);
            }
            let operation = current.conversation.operation.as_ref();
            let revision = refresh_replay_revision(
                sequence,
                operation.map(|operation| {
                    (
                        operation.sequence,
                        refresh_request(&operation.intent).map(|intent| intent.revision),
                    )
                }),
            )
            .ok_or(AgentOperationError::Conflict)?;
            let operation = operation.ok_or(AgentOperationError::Conflict)?;
            let mut next = current.clone();
            match retained_recovery(operation.intent.kind(), operation.state, evidence) {
                RecoveryAction::ConfirmContext => {
                    next.conversation.managed_guidance_revision = revision;
                    next.conversation.settings = confirmed_settings(&current, &operation.intent)
                        .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?;
                    next.conversation
                        .operation
                        .as_mut()
                        .expect("checked")
                        .mark_execution_observed(at.clone())
                        .map_err(|e| AgentOperationError::Corrupt(e.to_string()))?;
                }
                RecoveryAction::RetireContext => {
                    let failure = super::AgentOperationFailure::new(
                        "managed_context_identity_changed",
                        "retained maintenance authority no longer matches this runtime",
                        at.clone(),
                    )
                    .map_err(|e| AgentOperationError::Corrupt(e.to_string()))?;
                    next.conversation
                        .operation
                        .as_mut()
                        .expect("checked")
                        .retire_lost_runtime(failure)
                        .map_err(|e| AgentOperationError::Corrupt(e.to_string()))?;
                }
                RecoveryAction::None => return Ok(current),
                _ => return Err(AgentOperationError::Conflict),
            }
            let logs = vec![operation_log(&next, sequence)?];
            match self.commit_change(&current, next, logs, at).await {
                Ok((agent, _)) => return Ok(agent),
                Err(AgentOperationError::Conflict) => continue,
                Err(error) => return Err(error),
            }
        }
        Err(AgentOperationError::Conflict)
    }
}

// formal: core — Bind the current owner and Agent activity to the exact retained refresh. | managed_refresh::rules::refresh_replay_authorized
fn context_replay_matches(owner_current: bool, current: &Agent, operation: &AgentOperationRecord) -> bool {
    let activity = RefreshReplayActivity {
        owner_current,
        status: current.status,
        stop_requested: current.requested_stop_reason.is_some(),
        work_settled: current.work.is_settled(),
        active_turn: current.conversation.active_turn,
    };
    let expected = refresh_intent(&operation.intent).map(|intent| (refresh_record(operation), intent));
    let observed = current.managed_context_for_replay().and_then(|record| {
        refresh_intent(&record.intent).map(|intent| (refresh_record(record), intent))
    });
    refresh_replay_authorized(activity, expected, observed)
}

// formal: no decision — Borrow each delivery field of the observed operation.
fn refresh_record(record: &AgentOperationRecord) -> RefreshReplayRecord<'_> {
    let AgentOperationRecord {
        sequence,
        runtime_generation,
        turn_sequence,
        intent: _,
        state,
        dispatch_fenced_at,
        write_confirmed_at,
        execution_observed_at,
        failed_at,
        failure,
    } = record;
    RefreshReplayRecord {
        sequence: *sequence,
        generation: *runtime_generation,
        turn: *turn_sequence,
        delivery: *state,
        fenced_at: dispatch_fenced_at,
        confirmed_at: write_confirmed_at.as_deref(),
        observed_at: execution_observed_at.as_deref(),
        failed_at: failed_at.as_deref(),
        failure: failure.as_ref().map(|failure| {
            let super::AgentOperationFailure { code, detail, occurred_at } = failure;
            (code.as_str(), detail.as_str(), occurred_at.as_str())
        }),
    }
}

// formal: no decision — Keep the original retained refresh fields in the replay projection.
fn refresh_intent(intent: &AgentOperationIntent) -> Option<RefreshReplayIntent<'_>> {
    refresh_request(intent).map(|request| RefreshReplayIntent {
        origin: request.origin,
        revision: request.revision,
        receipt: request.receipt,
        guidance: request.guidance,
        prior_guidance: request.prior_guidance,
        settings: setting_fields(request.settings),
        working_directory: request.working_directory,
    })
}

// formal: blocked — Project only the original Layer 2 refresh intent and retain its exact fields. | Layer 2 AgentOperationIntent | The original intent selects the projection before project_retained_refresh. | agent_managed_context::refresh_request_retains_the_raw_intent_fields
fn refresh_request(intent: &AgentOperationIntent) -> Option<RefreshRequest<'_, super::AgentSettings>> {
    let observed = match intent {
        AgentOperationIntent::RefreshContext {
            service_origin,
            revision,
            readiness_receipt,
            guidance,
            previous_guidance,
            settings,
            working_directory,
        } => RetainedRefresh::Context {
            origin: service_origin.as_deref(),
            revision: *revision,
            receipt: readiness_receipt,
            guidance,
            prior_guidance: previous_guidance,
            settings,
            working_directory: working_directory.as_deref(),
        },
        AgentOperationIntent::UpdateSettings { .. }
        | AgentOperationIntent::SendMessage { .. }
        | AgentOperationIntent::Steer { .. }
        | AgentOperationIntent::Interrupt
        | AgentOperationIntent::AnswerApproval { .. } => RetainedRefresh::Other,
    };
    project_retained_refresh(observed)
}

struct ContextReplayGuard {
    store: Arc<dyn super::AgentOperationStore>,
    owner: Arc<Authority>,
    target: AgentRuntimeTarget,
    operation: AgentOperationRecord,
}

#[async_trait::async_trait]
impl ConversationInputGuard for ContextReplayGuard {
    // formal: core — Recheck the retained refresh and bind it to the original writer and current parent. | managed_refresh::rules::refresh_guard
    async fn check(&self) -> Result<(), AdapterError> {
        let refused = || AdapterError::Unavailable("retained context authority changed".into());
        self.owner.check().await.map_err(|_| refused())?;
        let agent = self
            .store
            .get_agent(&self.target.agent_id)
            .await
            .map_err(|_| refused())?
            .ok_or_else(refused)?;
        let parent = self
            .store
            .get_sandbox(&agent.sandbox_id)
            .await
            .map_err(|_| refused())?
            .ok_or_else(refused)?;
        let activity = RefreshGuardActivity::Replay {
            current: context_replay_matches(self.owner.is_current(), &agent, &self.operation),
        };
        let observed = runtime_target(&agent).ok();
        if !refresh_guard(
            activity,
            binding(&self.target),
            observed.as_ref().map(binding),
            agent.owner.as_str(),
            parent.owner.as_str(),
            parent.status,
            parent.lifecycle.checkpoint_capture.as_ref(),
        )
        {
            return Err(refused());
        }
        Ok(())
    }
}

// formal: core — Write the exact retained refresh using the checked sequence and original settings conversion. | managed_refresh::rules::refresh_write_request
fn refresh_input(
    intent: &AgentOperationIntent,
    operation_sequence: u64,
) -> Option<ConversationInput> {
    let (request, operation_sequence) =
        refresh_write_request(refresh_request(intent), operation_sequence)?;
    let ConversationInput::Configure {
        model,
        reasoning_effort,
        permission,
        ..
    } = request.settings.runtime_input()
    else {
        unreachable!("settings input");
    };
    Some(ConversationInput::RefreshContext {
        service_origin: request.origin.map(str::to_owned),
        operation_sequence,
        readiness_receipt: request.receipt.to_owned(),
        guidance: request.guidance.to_owned(),
        previous_guidance: request.prior_guidance.to_vec(),
        model,
        reasoning_effort,
        permission,
        working_directory: request.working_directory.map(str::to_owned),
    })
}

pub(super) struct RefreshInputGuard {
    pub store: std::sync::Arc<dyn super::AgentOperationStore>,
    pub target: AgentRuntimeTarget,
    pub sequence: u64,
}
#[async_trait::async_trait]
impl ConversationInputGuard for RefreshInputGuard {
    // formal: core — Dispatch only at the idle boundary for the original fenced refresh, runtime and parent. | managed_refresh::rules::refresh_guard
    async fn check(&self) -> Result<(), AdapterError> {
        let refused = || {
            AdapterError::Unavailable(
                "managed context authority changed before dispatch".into(),
            )
        };
        let agent = self
            .store
            .get_agent(&self.target.agent_id)
            .await
            .map_err(|_| refused())?
            .ok_or_else(refused)?;
        let parent = self
            .store
            .get_sandbox(&agent.sandbox_id)
            .await
            .map_err(|_| refused())?
            .ok_or_else(refused)?;
        let activity = RefreshGuardActivity::Dispatch {
            idle: idle_except_current_operation(&agent),
            sequence: self.sequence,
            operation: agent.conversation.operation.as_ref().map(|operation| {
                (
                    operation.sequence,
                    operation.state,
                    matches!(operation.intent, AgentOperationIntent::RefreshContext { .. }),
                )
            }),
        };
        let observed = runtime_target(&agent).ok();
        if !refresh_guard(
            activity,
            binding(&self.target),
            observed.as_ref().map(binding),
            agent.owner.as_str(),
            parent.owner.as_str(),
            parent.status,
            parent.lifecycle.checkpoint_capture.as_ref(),
        )
        {
            return Err(refused());
        }
        Ok(())
    }
}

#[test]
fn refresh_request_retains_the_raw_intent_fields() {
    use cma_conversation_types::sandbox::AgentApprovalDecision;

    let settings = super::AgentSettings {
        model: "model-23".into(),
        reasoning_effort: layer2_core::profiles::ThinkingEffort::High,
        permission_mode: layer2_core::profiles::PermissionLevel::Guarded,
        system_prompt: Some("prompt-31".into()),
    };
    let intent = AgentOperationIntent::RefreshContext {
        service_origin: Some("origin-17".into()),
        revision: 41,
        readiness_receipt: "receipt-29".into(),
        guidance: "guidance-13".into(),
        previous_guidance: vec!["first".into(), "second".into()],
        settings: settings.clone(),
        working_directory: Some("/work/project".into()),
    };
    let request = refresh_request(&intent).unwrap();
    assert_eq!(request.origin, Some("origin-17"));
    assert_eq!(request.revision, 41);
    assert_eq!(request.receipt, "receipt-29");
    assert_eq!(request.guidance, "guidance-13");
    assert_eq!(request.prior_guidance, ["first", "second"]);
    assert_eq!(request.settings, &settings);
    assert_eq!(request.working_directory, Some("/work/project"));

    for intent in [
        AgentOperationIntent::UpdateSettings { settings, previous: None },
        AgentOperationIntent::send_message("send"),
        AgentOperationIntent::steer("steer"),
        AgentOperationIntent::Interrupt,
        AgentOperationIntent::AnswerApproval {
            approval_id: "approval-7".into(),
            decision: AgentApprovalDecision::Deny,
        },
    ] {
        assert!(refresh_request(&intent).is_none(), "{intent:?}");
    }
}
