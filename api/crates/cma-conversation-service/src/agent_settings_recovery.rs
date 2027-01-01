use super::agent_operation_dispatch::{operation_log, runtime_target};
use super::agent_operation_service::{AgentOperationService, MAX_OPERATION_COMMIT_RETRIES};
use super::{
    Agent, AgentOperationError, AgentOperationIntent, AgentOperationRecord, AgentRuntimeInputSender,
    AgentRuntimeTarget, AgentSettings,
};
use crate::settings_replay::rules::{
    replay_lease, replay_operation, replay_runtime, replay_settings, ReplayOperation, RuntimeBinding,
    SettingFields, WorkerLease,
};
use layer2_core::sandbox::retained_operation_recovery::{
    retained_recovery, RecoveryAction, ReplayEvidence,
};
use cma_sandbox_domain::agent_work_authority::AgentWorkAuthority;
use layer2_core::{agent_ownership::Authority, now_rfc3339};
use layer2_core::sandbox::AgentRuntimeSendOutcome as ConversationSendOutcome;

enum ReplayAuthority<'a> {
    Sender {
        owner: &'a Authority,
        operation: &'a AgentOperationRecord,
    },
    Worker(&'a AgentWorkAuthority),
}

impl ReplayAuthority<'_> {
    // formal: core — Verify the retained sender operation or worker lease at the current read. | settings_replay::rules::replay_operation
    fn permits(&self, current: &Agent, target: &AgentRuntimeTarget, at: &str) -> bool {
        match self {
            Self::Sender { owner, operation } => {
                let record = current.conversation.operation.as_ref();
                let admitted = replay_operation(
                    owner.is_current(),
                    current.status,
                    current.requested_stop_reason.is_some(),
                    current.work.is_settled(),
                    current.conversation.active_turn,
                    operation.sequence,
                    target.runtime_generation,
                    record.map(|record| ReplayOperation {
                        sequence: record.sequence,
                        generation: record.runtime_generation,
                    }),
                );
                match record {
                    Some(record) if admitted => {
                        same_settings_intent(&operation.intent, &record.intent)
                    }
                    _ => false,
                }
            }
            Self::Worker(authority) => {
                let observed = current.work.lease.as_ref().map(|lease| WorkerLease {
                    holder: &lease.holder,
                    fence: lease.fence,
                    expires_at: lease.expires_at.as_bytes(),
                });
                replay_lease(&authority.holder, authority.fence, at.as_bytes(), observed)
            }
        }
    }
}

impl AgentOperationService {
    /// Finish an already admitted absolute update on a verified replacement
    /// connection. A failed replay cannot disprove the original delivery.
    // formal: core — Keep the captured owner, settled original sequence and exact settings intent. | settings_replay::rules::replay_operation
    pub async fn restore_pending_settings(
        &self,
        observed: &Agent,
        input: &AgentRuntimeInputSender,
    ) -> Result<(), AgentOperationError> {
        let Some(operation) = observed
            .conversation
            .operation
            .as_ref()
            .filter(|_| observed.settings_pending())
        else {
            return Ok(());
        };
        let settings = observed
            .conversation
            .settings
            .as_ref()
            .ok_or(AgentOperationError::StaleWorkAuthority)?;
        let target = runtime_target(observed)?;
        let owner = layer2_core::agent_ownership::execution_authority()
            .filter(|owner| owner.token.agent_id == target.agent_id && owner.is_current())
            .ok_or(AgentOperationError::StaleWorkAuthority)?;
        match self
            .send_settings_restore(input, &owner, &target, operation.sequence, settings)
            .await
        {
            ConversationSendOutcome::WriteConfirmed => {}
            ConversationSendOutcome::PreWriteFailure(error)
            | ConversationSendOutcome::Ambiguous(error) => {
                return Err(AgentOperationError::RuntimeUnavailable(error.to_string()));
            }
        }
        self.confirm_replay(
            &target,
            settings,
            ReplayAuthority::Sender {
                owner: &owner,
                operation,
            },
        )
        .await
    }

    /// Record acknowledged absolute settings replay under the current worker
    /// lease. User input remains fenced until this durable confirmation commits.
    // formal: core — Compare the stored worker lease at the original clock sample. | settings_replay::rules::replay_lease
    pub async fn confirm_settings_replayed(
        &self,
        target: &AgentRuntimeTarget,
        authority: &AgentWorkAuthority,
        settings: &AgentSettings,
    ) -> Result<(), AgentOperationError> {
        self.confirm_replay(target, settings, ReplayAuthority::Worker(authority))
            .await
    }

    // formal: core — Preserve the exact runtime, original settings and retry budget. | settings_replay::rules::replay_runtime
    async fn confirm_replay(
        &self,
        target: &AgentRuntimeTarget,
        settings: &AgentSettings,
        authority: ReplayAuthority<'_>,
    ) -> Result<(), AgentOperationError> {
        for _ in 0..MAX_OPERATION_COMMIT_RETRIES {
            let current = self.read_operation_agent(&target.agent_id).await?;
            let at = now_rfc3339();
            if !authority.permits(&current, target, &at)
                || !replay_runtime(binding(target), binding(&runtime_target(&current)?))
                || !replay_settings(Some(setting_fields(settings)), current.conversation.settings.as_ref().map(setting_fields))
            {
                return Err(AgentOperationError::StaleWorkAuthority);
            }
            let Some(operation) = current.conversation.operation.as_ref().filter(|operation| {
                matches!(
                    retained_recovery(
                        operation.intent.kind(),
                        operation.state,
                        ReplayEvidence::ExactReceipt
                    ),
                    RecoveryAction::ConfirmSettings
                )
            }) else {
                return Ok(());
            };
            let sequence = operation.sequence;
            let mut next = current.clone();
            next.conversation
                .operation
                .as_mut()
                .expect("checked")
                .mark_execution_observed(at.clone())
                .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?;
            let logs = vec![operation_log(&next, sequence)?];
            match self.commit_change(&current, next, logs, at).await {
                Ok(_) => return Ok(()),
                Err(AgentOperationError::Conflict) => continue,
                Err(error) => return Err(error),
            }
        }
        Err(AgentOperationError::Conflict)
    }
}

// formal: no decision — Borrow the exact fields of the runtime target.
pub(super) fn binding(target: &AgentRuntimeTarget) -> RuntimeBinding<'_> {
    RuntimeBinding {
        agent: target.agent_id.as_str(),
        conversation: &target.conversation_id,
        generation: target.runtime_generation,
    }
}

// formal: no decision — Project the four retained fields without parsing, formatting or normalization.
pub(super) fn setting_fields(settings: &AgentSettings) -> SettingFields<'_> {
    SettingFields {
        model: &settings.model,
        effort: settings.reasoning_effort as u8,
        permission: settings.permission_mode as u8,
        prompt: settings.system_prompt.as_deref(),
    }
}

// formal: core — Compare desired and previous settings only for the original update kind. | settings_replay::rules::replay_settings
fn same_settings_intent(expected: &AgentOperationIntent, current: &AgentOperationIntent) -> bool {
    match (expected, current) {
        (
            AgentOperationIntent::UpdateSettings { settings: desired, previous: before },
            AgentOperationIntent::UpdateSettings { settings: observed, previous: after },
        ) => replay_settings(Some(setting_fields(desired)), Some(setting_fields(observed)))
            && replay_settings(before.as_ref().map(setting_fields), after.as_ref().map(setting_fields)),
        _ => false,
    }
}
