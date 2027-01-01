//! Apply owner preferences through the original conversation operation.

use std::sync::Arc;

use layer2_core::sandbox::{
    Agent, AgentInstructionPolicy, AgentLogKind, AgentOperationError, AgentPreferencesUpdate,
};
use layer2_core::{now_rfc3339, AgentId, Caller};

use crate::agent_operation_dispatch::runtime_target;
use crate::agent_operation_service::{AgentOperationService, MAX_OPERATION_COMMIT_RETRIES};
use crate::operation_admission::rules::{preference_title, preferences_revision, PreferenceTitle};
use crate::settings_replay::rules::settings_prompt_support;

impl AgentOperationService {
    // formal: no decision — Replace the instruction policy on a copy of the same Service.
    pub fn with_instruction_policy(&self, policy: Arc<dyn AgentInstructionPolicy>) -> Arc<Self> {
        Arc::new(Self {
            instruction_policy: policy,
            ..self.clone()
        })
    }

    // formal: no decision — Pass the original Agent to the configured instruction policy.
    pub fn owner_system_prompt(&self, agent: &Agent) -> String {
        self.instruction_policy.owner_prompt(agent)
    }

    // formal: core — Use the original runtime's support reply and refuse when there is no reply. | settings_replay::rules::settings_prompt_support
    pub async fn system_prompt_supported(&self, agent: &Agent) -> bool {
        let Ok(target) = runtime_target(agent) else {
            return settings_prompt_support(None);
        };
        let observed = match self.runtimes.resolve(&target).await {
            Ok(runtime) => Some(runtime.input.system_prompt_supported().await),
            Err(_) => None,
        };
        settings_prompt_support(observed)
    }

    // formal: core — Require the requested revision and retain the title no-op and refusal order. | operation_admission::rules::preference_title
    pub async fn update_preferences(
        &self,
        caller: &Caller,
        id: &AgentId,
        update: AgentPreferencesUpdate,
    ) -> Result<Agent, AgentOperationError> {
        self.require_owner_authority(caller)?;
        update.validate()?;
        for _ in 0..MAX_OPERATION_COMMIT_RETRIES {
            let (current, parent_snapshot) = self.owned_agent(caller, id).await?;
            if !preferences_revision(
                current.conversation.preferences.revision,
                None,
                Some(update.expected_revision()),
            ) {
                return Err(AgentOperationError::PreferencesRevisionMismatch);
            }
            match &update {
                AgentPreferencesUpdate::SystemPrompt { system_prompt, .. } => {
                    let mut settings = current.settings();
                    settings.system_prompt =
                        Some(self.instruction_policy.compose(&current, system_prompt));
                    // The private expected preference revision is rechecked on every
                    // admission retry, including when no resource sharing is composed.
                    return self
                        .update_settings_with_revision(
                            caller,
                            id,
                            settings,
                            update.expected_revision(),
                        )
                        .await;
                }
                AgentPreferencesUpdate::Title { title, .. } => {
                    let title_plan = preference_title(
                        current.conversation.preferences.title.as_deref(),
                        title,
                        current.status,
                        current.conversation.runtime_generation,
                        update.expected_revision(),
                    );
                    if title_plan == PreferenceTitle::Keep {
                        return Ok(current);
                    }
                    if title_plan == PreferenceTitle::StatusConflict {
                        return Err(AgentOperationError::StatusConflict {
                            status: current.status,
                        });
                    }
                    let (parent, _) = self.parent_admission(&current, parent_snapshot).await?;
                    let PreferenceTitle::Write(revision) = title_plan else {
                        return Err(AgentOperationError::Corrupt(
                            "preferences revision overflow".into(),
                        ));
                    };
                    let mut next = current.clone();
                    next.conversation.preferences.title = Some(title.clone());
                    next.conversation.preferences.revision = revision;
                    let logs = vec![AgentLogKind::TitleSet {
                        title: title.clone(),
                        source: "owner_override".into(),
                    }];
                    match self
                        .commit_admission(&current, next, logs, now_rfc3339(), parent)
                        .await
                    {
                        Ok((agent, _)) => return Ok(agent),
                        Err(AgentOperationError::Conflict) => continue,
                        Err(error) => return Err(error),
                    }
                }
            }
        }
        Err(AgentOperationError::ConfigurationAdmissionConflict)
    }
}

impl AgentOperationService {
    // formal: no decision — Forward the original preferences request and its resulting caller and authority, propagating the first error.
    pub async fn update_preferences_authorized(
        &self,
        authority: &layer2_core::sandbox::AgentSettingsAuthorization,
    ) -> Result<Agent, AgentOperationError> {
        let (agent_id, update, authority) =
            authority.preferences_request(self.instruction_policy.as_ref())?;
        self.with_settings_authority(authority.clone())
            .update_preferences(authority.caller(), agent_id, update)
            .await
    }
}
