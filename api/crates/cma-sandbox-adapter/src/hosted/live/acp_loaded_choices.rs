//! Restore acknowledged settings after the provider loads a conversation.
use std::time::Duration;

use super::acp::Bridge;
use super::acp_settings::confirm_effort;
use super::retained_json::JsonFrame;
use crate::ingress_budget::diagnostic::text;
use crate::AdapterError;
use cma_sandbox_contract::{RetainedAgentSettings, RetainedChoiceRestore};

use crate::hosted::acp_loaded_choices_rules as rules;
use rules::{ChoiceReply, EffortOutcome, ReplyPhase, RetainedPlan};

#[cfg(test)]
#[path = "acp_loaded_choices/tests.rs"]
mod tests;

const CHOICE_RETRY_DELAY: Duration = Duration::from_millis(200);

// formal: no decision — Project the presence and Serde JSON kind of the error field.
fn error_shape(response: &JsonFrame) -> Option<bool> {
    response.get("error").map(serde_json::Value::is_object)
}

impl Bridge {
    // formal: blocked — Restore freshly loaded choices and report the last reload outcome. | Retained settings and Tokio RPC | Tokio ACP calls and tracing execute restore_plan and after_reload. | hosted::live::acp::tests::open_completion_tests::retained_resume::loaded_choices::loaded_model_catalogue_refusal_is_retried_once_then_owner_can_change_model
    pub(super) async fn restore_retained_configuration(
        &self,
        agent_id: &str,
        session: &str,
        settings: Option<&RetainedAgentSettings>,
        loaded: bool,
        channel: bool,
    ) -> crate::Result<RetainedChoiceRestore> {
        let plan = rules::restore_plan(
            settings.map(|settings| {
                (
                    settings,
                    settings.model.as_deref(),
                    settings.reopened_before_attach,
                    settings.restart_instructions.as_deref(),
                )
            }),
            loaded,
            channel,
        );
        let (settings, choices, instructions) = match plan {
            RetainedPlan::Skip { channel_low } => {
                if channel_low {
                    self.configure_channel_effort(session).await;
                }
                return Ok(RetainedChoiceRestore::NotAttempted);
            }
            RetainedPlan::Restore {
                settings,
                choices,
                instructions,
            } => (settings, choices, instructions),
        };
        let mut retry_available = true;
        let restored = if choices {
            self.restore_loaded_choices(session, settings, &mut retry_available)
                .await?
        } else {
            RetainedChoiceRestore::NotAttempted
        };
        let after_reload = match instructions {
            Some(instructions) => {
                self.restore_restart_instructions(
                    session,
                    settings,
                    instructions,
                    &mut retry_available,
                )
                .await?
            }
            None => None,
        };
        let restored = rules::after_reload(restored, after_reload);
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

    // formal: blocked — Distinguish refused settings from an unconfirmed provider reply. | Runtime JSON and Tokio RPC | Tokio ACP calls and serde_json frame reads supply model_request, reply_action and effort_outcome. | hosted::live::acp::tests::open_completion_tests::retained_resume::loaded_choices::loaded_choices_retry_old_and_new_error_replies_but_require_an_acknowledgement
    pub(super) async fn restore_loaded_choices(
        &self,
        session: &str,
        settings: &RetainedAgentSettings,
        retry_available: &mut bool,
    ) -> crate::Result<RetainedChoiceRestore> {
        let Ok(model) = rules::model_request(settings.model.as_deref()) else {
            return Ok(RetainedChoiceRestore::NotAttempted);
        };
        let effort = settings.reasoning_effort;
        let response = self
            .retry_choice_error(retry_available, || self.set_model(session, model, effort))
            .await?;
        match rules::reply_action(
            ReplyPhase::Model {
                result_is_object: response
                    .get("result")
                    .is_some_and(serde_json::Value::is_object),
            },
            error_shape(&response),
        ) {
            ChoiceReply::Refused => return Ok(RetainedChoiceRestore::ModelAndEffortRefused),
            ChoiceReply::Malformed => {
                return Err(AdapterError::Unavailable(text(
                    "runtime did not acknowledge requested model",
                )));
            }
            ChoiceReply::CheckAcknowledgement => {}
        }
        drop(response);
        let response = self
            .retry_choice_error(retry_available, || self.set_effort(session, effort))
            .await?;
        let result = match rules::reply_action(ReplyPhase::Effort, error_shape(&response)) {
            ChoiceReply::Refused => return Ok(RetainedChoiceRestore::EffortRefused),
            ChoiceReply::Malformed | ChoiceReply::CheckAcknowledgement => {
                super::acp::rpc_result("session/set_config_option", response).map_err(|_| {
                    AdapterError::Unavailable(text(
                        "runtime did not acknowledge requested reasoning effort",
                    ))
                })?
            }
        };
        match rules::effort_outcome(confirm_effort(&result, effort).is_ok()) {
            EffortOutcome::Applied => Ok(RetainedChoiceRestore::Applied),
            EffortOutcome::Unavailable => Err(AdapterError::Unavailable(text(
                "runtime did not acknowledge requested reasoning effort",
            ))),
        }
    }

    // formal: blocked — Spend one retry across the full attachment. | RPC and Tokio retry delay | Async ACP RPC and Tokio sleep execute retry_plan with one shared budget. | hosted::live::acp::tests::open_completion_tests::retained_resume::loaded_choices::loaded_choices_retry_old_and_new_error_replies_but_require_an_acknowledgement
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
        let (resend, remaining) = rules::retry_plan(error_shape(&first), *retry_available);
        *retry_available = remaining;
        if resend {
            drop(first);
            tokio::time::sleep(CHOICE_RETRY_DELAY).await;
            send().await
        } else {
            Ok(first)
        }
    }
}
