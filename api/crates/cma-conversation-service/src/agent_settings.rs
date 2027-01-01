//! Apply the owner's settings through the conversation operation receiver.

use cma_sandbox_domain::agent_input_idle::{agent_input_idle, AgentInputActivity};
use layer2_core::sandbox::{
    Agent, AgentOperationError, AgentOperationIntent, AgentSettings, ReconnectOnDrop,
};
use layer2_core::{now_rfc3339, AgentId, Caller, RuntimeCapability};

use crate::agent_operation_dispatch::{
    new_operation, next_sequence, operation_log, runtime_target, PreWriteRollback,
    PreparedAgentOperation,
};
use crate::agent_operation_service::{AgentOperationService, MAX_OPERATION_COMMIT_RETRIES};
use crate::agent_operation_settlement::should_reconnect_after_dispatch;
use crate::agent_settings_recovery::setting_fields;
use crate::operation_admission::rules::{capability_operation_result, preferences_revision};
use crate::operation_commit::rules::operation_last_sequence;
use crate::settings_replay::rules::{changed_system_prompt, replay_settings};

impl AgentOperationService {
    /// Apply an absolute configuration while the conversation is idle. The
    /// dispatch fence and desired settings become durable before the first RPC.
    // formal: core — Use the ordinary settings path with no request revision. | operation_admission::rules::preferences_revision
    pub async fn update_settings(
        &self,
        caller: &Caller,
        id: &AgentId,
        settings: AgentSettings,
    ) -> Result<Agent, AgentOperationError> {
        self.update_settings_inner(caller, id, settings, None).await
    }

    // formal: core — Check the exact requested preference revision on every admission read. | operation_admission::rules::preferences_revision
    pub(super) async fn update_settings_with_revision(
        &self,
        caller: &Caller,
        id: &AgentId,
        settings: AgentSettings,
        expected_revision: u64,
    ) -> Result<Agent, AgentOperationError> {
        self.update_settings_inner(caller, id, settings, Some(expected_revision))
            .await
    }

    // formal: core — Check the original authorized and requested revisions before selecting the dispatch. | operation_admission::rules::preferences_revision
    async fn update_settings_inner(
        &self,
        caller: &Caller,
        id: &AgentId,
        settings: AgentSettings,
        expected_revision: Option<u64>,
    ) -> Result<Agent, AgentOperationError> {
        self.require_owner_authority(caller)?;
        settings
            .validate()
            .map_err(|error| AgentOperationError::InvalidRequest(error.to_string()))?;
        for _ in 0..MAX_OPERATION_COMMIT_RETRIES {
            let (current, parent_snapshot) = self.owned_agent(caller, id).await?;
            let mut settings = settings.clone();
            if settings.system_prompt.is_none() {
                settings.system_prompt = current.settings().system_prompt;
            }
            let authorized_revision = self.settings_authority.as_ref().and_then(
                layer2_core::sandbox::AgentSettingsAuthorization::expected_preferences_revision,
            );
            if !preferences_revision(
                current.conversation.preferences.revision,
                authorized_revision,
                expected_revision,
            ) {
                return Err(AgentOperationError::PreferencesRevisionMismatch);
            }
            let activity = AgentInputActivity {
                status: current.status,
                work_settled: current.work.is_settled(),
                // Owned-Agent readback has already checked stop status. The first
                // message and dispatch refusals follow this status check.
                stop_requested: false,
                active_turn: current.conversation.active_turn,
                first_message: None,
                operation: None,
            };
            if !agent_input_idle(activity, &current.conversation.queued_messages) {
                return Err(AgentOperationError::StatusConflict {
                    status: current.status,
                });
            }
            self.require_first_message_settled(&current)?;
            self.require_dispatch_available(&current)?;
            capability_operation_result(
                current.capabilities.require([RuntimeCapability::Conversation]),
            )?;
            let current_settings = current.settings();
            if replay_settings(
                Some(setting_fields(&current_settings)),
                Some(setting_fields(&settings)),
            ) {
                return Ok(current);
            }
            let (parent, queues) = self.parent_admission(&current, parent_snapshot).await?;
            if queues {
                return Err(AgentOperationError::StatusConflict {
                    status: current.status,
                });
            }
            let target = runtime_target(&current)?;
            let required = vec![RuntimeCapability::Conversation];
            let connection = self
                .runtimes
                .resolve_for_settings(&target)
                .await
                .map_err(|error| AgentOperationError::RuntimeUnavailable(error.to_string()))?;
            capability_operation_result(
                connection.capabilities.require(required.iter().copied()),
            )?;
            let changing_prompt = changed_system_prompt(
                current_settings.system_prompt.as_deref(),
                settings.system_prompt.as_deref(),
            );
            if changing_prompt && !self.system_prompt_supported(&current).await {
                return Err(AgentOperationError::InvalidRequest(
                    "Update this Sandbox runtime when idle before changing Agent instructions"
                        .into(),
                ));
            }
            let at = now_rfc3339();
            let sequence = next_sequence(current.conversation.last_seq)?;
            let previous = current.conversation.settings.clone();
            let mut next = current.clone();
            next.conversation.settings = Some(settings.clone());
            if changing_prompt {
                next.conversation.preferences.revision =
                    operation_last_sequence(current.conversation.preferences.revision, 1)
                        .ok_or_else(|| {
                            AgentOperationError::Corrupt("preferences revision overflow".into())
                        })?;
            }
            let operation = new_operation(
                sequence,
                &target,
                sequence,
                AgentOperationIntent::UpdateSettings {
                    settings: settings.clone(),
                    previous: previous.clone(),
                },
                &at,
            )?;
            next.conversation.operation = Some(operation.clone());
            let logs = vec![operation_log(&next, sequence)?];
            let mut recovery = ReconnectOnDrop::new(self.runtimes.clone(), target.clone());
            recovery.await_settings_admission(connection.input, self.store.clone(), operation);
            match self
                .commit_admission(&current, next, logs, at, parent)
                .await
            {
                Ok(_) => {
                    recovery.settings_admitted();
                    let result = self
                        .dispatch_with_recovery(
                            PreparedAgentOperation {
                                target,
                                operation_sequence: sequence,
                                turn_sequence: sequence,
                                required,
                                input: settings.runtime_input(),
                                rollback: PreWriteRollback::Settings(previous),
                                queued_message_sequence: None,
                            },
                            None,
                            Some(&mut recovery),
                        )
                        .await;
                    recovery.set_armed(should_reconnect_after_dispatch(&result));
                    return result.map(|receipt| receipt.agent);
                }
                Err(AgentOperationError::Conflict) => {
                    recovery.set_armed(false);
                    continue;
                }
                Err(error) => {
                    recovery.set_armed(matches!(error, AgentOperationError::Unavailable(_)));
                    return Err(error);
                }
            }
        }
        Err(AgentOperationError::ConfigurationAdmissionConflict)
    }
}

impl AgentOperationService {
    /// Preserve the real caller and the existing durable Configure intent;
    /// recheck the same share before admission and at the ordered runtime write.
    // formal: no decision — Forward the original Configure request with its caller and authority, propagating the first error.
    pub async fn update_settings_authorized(
        &self,
        authority: &layer2_core::sandbox::AgentSettingsAuthorization,
    ) -> Result<Agent, AgentOperationError> {
        let (agent_id, settings) = authority.settings_request()?;
        self.with_settings_authority(authority.clone())
            .update_settings(authority.caller(), agent_id, settings.clone())
            .await
    }

    // formal: no decision — Carry the original settings authorization and clear the three unrelated command authorities.
    pub(super) fn with_settings_authority(
        &self,
        authority: layer2_core::sandbox::AgentSettingsAuthorization,
    ) -> Self {
        Self {
            settings_authority: Some(authority),
            command_claim: None,
            execution_authority: None,
            trigger_authority: None,
            ..self.clone()
        }
    }
}
