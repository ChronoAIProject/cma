//! Restore acknowledged settings after the provider loads a conversation.
use std::time::Duration;

use super::acp::Bridge;
use super::acp_choice_refusal::{classify_choice_refusal, RefusalAction};
use super::acp_settings::confirm_effort;
use super::retained_json::JsonFrame;
use crate::ingress_budget::diagnostic::text;
use crate::{AdapterError, RetainedAgentSettings, RetainedChoiceRestore};

const CHOICE_RETRY_DELAY: Duration = Duration::from_millis(200);

// formal: no decision — Project the returned JSON-RPC error object.
fn answered_with_error(response: &JsonFrame) -> bool {
    response
        .get("error")
        .is_some_and(serde_json::Value::is_object)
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
        let mut retry_available = true;
        let mut restored = if loaded || settings.reopened_before_attach {
            self.restore_loaded_choices(session, settings, &mut retry_available)
                .await?
        } else {
            RetainedChoiceRestore::NotAttempted
        };
        if let Some(instructions) = settings.restart_instructions.as_deref() {
            if let Some(after_reload) = self
                .restore_restart_instructions(session, settings, instructions, &mut retry_available)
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

    // formal: blocked — Use the provider's actual replies and the proved one-retry rule.
    pub(super) async fn restore_loaded_choices(
        &self,
        session: &str,
        settings: &RetainedAgentSettings,
        retry_available: &mut bool,
    ) -> crate::Result<RetainedChoiceRestore> {
        let Some(model) = settings.model.as_deref() else {
            return Ok(RetainedChoiceRestore::NotAttempted);
        };
        let effort = settings.reasoning_effort;
        let response = self
            .retry_choice_error(retry_available, || self.set_model(session, model, effort))
            .await?;
        if answered_with_error(&response) {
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
        let response = self
            .retry_choice_error(retry_available, || self.set_effort(session, effort))
            .await?;
        if answered_with_error(&response) {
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

    // formal: blocked — A live RPC supplies the answer. The proved refusal rule spends the attach's remaining retry only on an error response.
    async fn retry_choice_error<F, Fut>(
        &self,
        retry_available: &mut bool,
        send: F,
    ) -> crate::Result<JsonFrame>
    where
        F: Fn() -> Fut,
        Fut: std::future::Future<Output = crate::Result<JsonFrame>>,
    {
        let first = send().await?;
        match classify_choice_refusal(answered_with_error(&first), *retry_available) {
            RefusalAction::RetryOnce => {
                *retry_available = false;
                drop(first);
                tokio::time::sleep(CHOICE_RETRY_DELAY).await;
                send().await
            }
            RefusalAction::KeepCurrent | RefusalAction::AwaitConfirmation => Ok(first),
        }
    }
}
