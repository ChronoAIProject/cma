use super::agent_operation_dispatch::{operation_log, runtime_target};
use super::agent_operation_service::{operation_store_error, MAX_OPERATION_COMMIT_RETRIES};
use super::agent_settings_validation::{SettingsInputGuard, SettingsWrite};
use super::retained_operation_recovery::{retained_recovery, RecoveryAction, ReplayEvidence};
use super::{
    Agent, AgentOperationError, AgentOperationService, AgentRuntimeInputSender, AgentRuntimeTarget,
    AgentSettings, AgentStatus, AgentWorkAuthority,
};
use crate::now_rfc3339;
use layer3_adapter::ConversationSendOutcome;
use std::sync::Arc;

impl AgentOperationService {
    /// Finish an already admitted absolute update on a verified replacement
    /// connection. A failed replay cannot disprove the original delivery.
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
        let owner = crate::agent_ownership::execution_authority()
            .filter(|owner| owner.token.agent_id == target.agent_id && owner.is_current())
            .ok_or(AgentOperationError::StaleWorkAuthority)?;
        let guard = SettingsInputGuard {
            write: SettingsWrite::Restore {
                owner: owner.clone(),
                settings: settings.clone(),
            },
            store: self.store.clone(),
            target: target.clone(),
            sequence: operation.sequence,
        };
        match input
            .send_guarded(settings.runtime_input(), Arc::new(guard))
            .await
        {
            ConversationSendOutcome::WriteConfirmed => {}
            ConversationSendOutcome::PreWriteFailure(error)
            | ConversationSendOutcome::Ambiguous(error) => {
                return Err(AgentOperationError::RuntimeUnavailable(error.to_string()));
            }
        }
        self.confirm_replay(&target, settings, |current, _| {
            owner.is_current()
                && current.status == AgentStatus::Ready
                && current.requested_stop_reason.is_none()
                && current.work.is_settled()
                && current.conversation.active_turn.is_none()
                && current
                    .conversation
                    .operation
                    .as_ref()
                    .is_some_and(|record| {
                        record.sequence == operation.sequence
                            && record.intent == operation.intent
                            && record.runtime_generation == target.runtime_generation
                    })
        })
        .await
    }

    /// Record acknowledged absolute settings replay under the current worker
    /// lease. User input remains fenced until this durable confirmation commits.
    pub async fn confirm_settings_replayed(
        &self,
        target: &AgentRuntimeTarget,
        authority: &AgentWorkAuthority,
        settings: &AgentSettings,
    ) -> Result<(), AgentOperationError> {
        self.confirm_replay(target, settings, |current, at| {
            current.work.owns(&authority.holder, authority.fence)
                && current
                    .work
                    .lease
                    .as_ref()
                    .is_some_and(|lease| lease.expires_at.as_str() > at)
        })
        .await
    }

    async fn confirm_replay(
        &self,
        target: &AgentRuntimeTarget,
        settings: &AgentSettings,
        authorized: impl Fn(&Agent, &str) -> bool,
    ) -> Result<(), AgentOperationError> {
        for _ in 0..MAX_OPERATION_COMMIT_RETRIES {
            let current = self
                .store
                .get_agent(&target.agent_id)
                .await
                .map_err(operation_store_error)?
                .ok_or(AgentOperationError::NotFound)?;
            let at = now_rfc3339();
            if !authorized(&current, &at)
                || runtime_target(&current)? != *target
                || current.conversation.settings.as_ref() != Some(settings)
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
