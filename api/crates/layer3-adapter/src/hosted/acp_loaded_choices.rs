//! Restore acknowledged settings after the provider loads a conversation.
use std::time::Duration;

use super::acp::Bridge;
use super::acp_choice_refusal::{
    classify_choice_refusal, ChoiceCall, RefusalAction, RefusalDetail,
};
use super::acp_settings::confirm_effort;
use super::retained_json::JsonFrame;
use crate::ingress_budget::diagnostic::text;
use crate::{AdapterError, RetainedAgentSettings, RetainedChoiceRestore};

const CATALOGUE_RETRY_DELAY: Duration = Duration::from_millis(200);

// formal: core — Read the live JSON-RPC response for the choice refusal rule.
fn refusal_action(frame: &JsonFrame, method: ChoiceCall, retry_available: bool) -> RefusalAction {
    let code = frame
        .pointer("/error/code")
        .and_then(serde_json::Value::as_i64);
    let detail = frame
        .pointer("/error/data/details")
        .and_then(serde_json::Value::as_str);
    let detail = match detail {
        Some(detail) if detail.starts_with("Unknown model ") => RefusalDetail::UnknownModel,
        Some(detail) if detail.starts_with("Unsupported reasoning effort ") => {
            RefusalDetail::UnsupportedModelEffort
        }
        Some(detail) if detail.starts_with("Unsupported reasoning effort: ") => {
            RefusalDetail::UnsupportedConfigEffort
        }
        _ => RefusalDetail::Other,
    };
    classify_choice_refusal(method, code, detail, retry_available)
}

impl Bridge {
    // formal: blocked — Apply the selected choices and instructions using live runtime acknowledgement.
    pub(super) async fn restore_retained_configuration(
        &self,
        agent_id: &str,
        session: &str,
        settings: Option<&RetainedAgentSettings>,
        loaded: bool,
        channel: bool,
    ) -> crate::Result<RetainedChoiceRestore> {
        let Some(settings) = settings.filter(|settings| settings.model.is_some()) else {
            if channel {
                self.configure_channel_effort(session).await;
            }
            return Ok(RetainedChoiceRestore::NotAttempted);
        };
        // A numbered native reopen may have loaded the session while the
        // runtime verified startup, before this bridge's greeting.
        let mut catalogue_retry = true;
        let mut restored = if loaded || settings.reopened_before_attach {
            self.restore_loaded_choices(session, settings, &mut catalogue_retry)
                .await?
        } else {
            RetainedChoiceRestore::NotAttempted
        };
        if let Some(instructions) = settings.restart_instructions.as_deref() {
            if let Some(after_reload) = self
                .restore_restart_instructions(session, settings, instructions, &mut catalogue_retry)
                .await?
            {
                restored = after_reload;
            }
        }
        match restored {
            RetainedChoiceRestore::ModelAndEffortRefused => {
                tracing::warn!(
                    agent_id,
                    choice = "model_and_effort",
                    "retained_agent_choice_refused"
                );
            }
            RetainedChoiceRestore::EffortRefused => {
                tracing::warn!(
                    agent_id,
                    choice = "reasoning_effort",
                    "retained_agent_choice_refused"
                );
            }
            _ => {}
        }
        Ok(restored)
    }

    // formal: blocked — Match the live provider acknowledgement and retry only its catalogue ambiguity.
    pub(super) async fn restore_loaded_choices(
        &self,
        session: &str,
        settings: &RetainedAgentSettings,
        catalogue_retry: &mut bool,
    ) -> crate::Result<RetainedChoiceRestore> {
        let Some(model) = settings.model.as_deref() else {
            return Ok(RetainedChoiceRestore::NotAttempted);
        };
        let effort = settings.reasoning_effort;
        let mut response = self.set_model(session, model, effort).await?;
        let mut refusal = refusal_action(&response, ChoiceCall::Model, *catalogue_retry);
        if matches!(refusal, RefusalAction::RetryOnce) {
            *catalogue_retry = false;
            // One retry for the entire attach, including legacy instruction recovery.
            drop(response);
            tokio::time::sleep(CATALOGUE_RETRY_DELAY).await;
            response = self.set_model(session, model, effort).await?;
            refusal = refusal_action(&response, ChoiceCall::Model, false);
        }
        if matches!(refusal, RefusalAction::KeepCurrent) {
            return Ok(RetainedChoiceRestore::ModelAndEffortRefused);
        }
        if response.get("error").is_some()
            || !response
                .get("result")
                .is_some_and(serde_json::Value::is_object)
        {
            return Err(AdapterError::Unavailable(text(
                "runtime did not acknowledge requested model",
            )));
        }
        drop(response);
        let response = self.set_effort(session, effort).await?;
        if matches!(
            refusal_action(&response, ChoiceCall::Effort, false),
            RefusalAction::KeepCurrent
        ) {
            return Ok(RetainedChoiceRestore::EffortRefused);
        }
        let result =
            super::acp::rpc_result("session/set_config_option", response).map_err(|_| {
                AdapterError::Unavailable(text(
                    "runtime did not acknowledge requested reasoning effort",
                ))
            })?;
        confirm_effort(&result, effort).map_err(|_| {
            AdapterError::Unavailable(text(
                "runtime did not acknowledge requested reasoning effort",
            ))
        })?;
        Ok(RetainedChoiceRestore::Applied)
    }
}
