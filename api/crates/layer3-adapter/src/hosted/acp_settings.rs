use super::acp::{Bridge, CALL_DEADLINE};
use crate::ingress_budget::diagnostic::text;
use crate::{AdapterError, PermissionLevel, ReasoningEffort};

#[path = "acp_settings_rules.rs"]
mod rules;
pub(super) use rules::JsonPoolFailure;

#[derive(serde::Serialize)]
#[serde(untagged, rename_all_fields = "camelCase")]
pub(super) enum SettingsRequest<'a> {
    List {
        cursor: Option<&'a str>,
    },
    Support {
        action: &'static str,
    },
    Model {
        session_id: &'a str,
        model_id: ModelChoice<'a>,
    },
    Effort {
        session_id: &'a str,
        config_id: &'static str,
        value: &'static str,
    },
    Mode {
        session_id: &'a str,
        mode_id: &'a str,
    },
    Instructions {
        action: &'static str,
        session_id: &'a str,
        system_prompt: &'a str,
    },
}

pub(super) struct ModelChoice<'a>(pub(super) &'a str, pub(super) ReasoningEffort);

impl std::fmt::Display for ModelChoice<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "{}[{}]", self.0, self.1.as_str())
    }
}

impl serde::Serialize for ModelChoice<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // The sizing serializer counts formatting growth before to_value can
        // create the combined model identifier.
        serializer.collect_str(self)
    }
}

// formal: no decision — Map each permission tag to its ACP mode identifier.
pub(in crate::hosted) fn permission_mode(permission: PermissionLevel) -> &'static str {
    match permission {
        PermissionLevel::Guarded => "read-only",
        PermissionLevel::Autonomous => "agent-full-access",
    }
}

// formal: core — Pass the actual JSON object observation to the rule and materialize its exact permission refusal. | hosted::acp_settings::rules::mode_acknowledgement
pub(super) fn confirm_mode_ack(frame: &super::retained_json::JsonFrame) -> crate::Result<()> {
    match rules::mode_acknowledgement(frame.is_object()) {
        rules::SettingsAcknowledgement::Confirmed => Ok(()),
        rules::SettingsAcknowledgement::Refused => Err(AdapterError::Unavailable(text(
            "runtime did not acknowledge requested permission",
        ))),
    }
}

// formal: core — Keep the absent field, non-array field and original array separate and project each actual option into the rule. | hosted::acp_settings::rules::effort_reply
pub(super) fn confirm_effort(
    frame: &super::retained_json::JsonFrame,
    effort: ReasoningEffort,
) -> crate::Result<()> {
    let options = frame.get("configOptions").map(|field| {
        field.as_array().map(|array| {
            array.iter().map(|option| {
                (
                    option.get("id").and_then(serde_json::Value::as_str),
                    option
                        .get("currentValue")
                        .and_then(serde_json::Value::as_str),
                )
            })
        })
    });
    match rules::effort_reply(options, effort.as_str()) {
        rules::SettingsAcknowledgement::Confirmed => Ok(()),
        rules::SettingsAcknowledgement::Refused => Err(AdapterError::Rejected(text(
            "runtime did not confirm requested reasoning effort",
        ))),
    }
}

// formal: core — Map the selected model validation result to the original diagnostic. | hosted::acp_settings::rules::model_id_allowed
fn validate_model(model: &str) -> crate::Result<()> {
    if !rules::model_id_allowed(model) {
        Err(AdapterError::Unsupported(text(
            "invalid conversation model",
        )))
    } else {
        Ok(())
    }
}

impl Bridge {
    pub(super) async fn configure_channel_effort(&self, session: &str) {
        let result = self
            .call_prepared(
                "session/set_config_option",
                &SettingsRequest::Effort {
                    session_id: session,
                    config_id: "reasoning_effort",
                    value: "low",
                },
                std::time::Duration::from_secs(1),
            )
            .await;
        let confirmed = result.as_ref().is_ok_and(|response| {
            response
                .get("configOptions")
                .and_then(serde_json::Value::as_array)
                .is_some_and(|options| {
                    options.iter().any(|option| {
                        option.get("id").and_then(serde_json::Value::as_str)
                            == Some("reasoning_effort")
                            && option
                                .get("currentValue")
                                .and_then(serde_json::Value::as_str)
                                == Some("low")
                            && option
                                .get("options")
                                .and_then(serde_json::Value::as_array)
                                .is_some_and(|values| {
                                    values.iter().any(|value| {
                                        value.get("value").and_then(serde_json::Value::as_str)
                                            == Some("low")
                                    })
                                })
                    })
                })
        });
        if confirmed {
            tracing::info!("channel session reasoning effort set to low");
        } else {
            // Effort is a latency preference, never delivery authority. An old
            // runtime or unsupported value must not prevent the input opening.
            // Do not retain remote error bodies or echoed session settings.
            tracing::warn!(
                "channel session reasoning effort was not confirmed; retaining runtime setting"
            );
        }
    }

    // formal: blocked — Apply acknowledged settings and optional instructions to the live session. | Tokio ACP transport | Await settings and optional instruction acknowledgements before clearing the deferred permission. | hosted::acp::tests::settings_tests::instruction_update_requires_exact_native_thread_and_content_acknowledgement
    pub(super) async fn configure_settings(
        &self,
        session: &str,
        model: &str,
        effort: ReasoningEffort,
        permission: PermissionLevel,
        system_prompt: Option<&str>,
    ) -> crate::Result<()> {
        validate_model(model)?;
        if let Some(prompt) = system_prompt {
            self.validate_instructions(prompt).await?;
        }
        self.configure_choices(session, model, effort, permission)
            .await?;
        if let Some(prompt) = system_prompt {
            self.apply_instructions(
                session,
                prompt,
                self.configure_choices(session, model, effort, permission),
            )
            .await?;
        }
        self.defer_attach_permission(None).await;
        Ok(())
    }

    // formal: blocked — Apply model, effort and permission through acknowledged runtime calls. | Tokio ACP transport | Await the model and effort effects before setting permission on the same session. | hosted::acp::tests::settings_tests::live_settings_wait_for_all_runtime_acknowledgements_without_prompting
    async fn configure_choices(
        &self,
        session: &str,
        model: &str,
        effort: ReasoningEffort,
        permission: PermissionLevel,
    ) -> crate::Result<()> {
        self.configure_model_and_effort(session, model, effort)
            .await?;
        self.restore_mode(session, permission_mode(permission), None)
            .await
            .map(drop)
    }

    // formal: blocked — Await ACP frames through Tokio and decode the Serde JSON RPC result through the diagnostic budget. model_reply selects the effort write and effort_acknowledged checks its readback. | hosted::acp::tests::settings_tests::rejected_model_has_no_configuration_effect_and_keeps_writer_usable
    async fn configure_model_and_effort(
        &self,
        session: &str,
        model: &str,
        effort: ReasoningEffort,
    ) -> crate::Result<()> {
        let response = self.set_model(session, model, effort).await?;
        let reply = super::acp::rpc_result("session/set_model", response).map(drop);
        let observed = match &reply {
            Ok(()) => rules::ModelObservation::Acknowledged,
            Err(AdapterError::Rejected(_)) => rules::ModelObservation::Rejected,
            Err(_) => rules::ModelObservation::Failed,
        };
        match rules::model_reply(observed) {
            rules::ModelReply::SetEffort => (),
            rules::ModelReply::Unsupported => {
                return Err(AdapterError::Unsupported(text(
                    "runtime does not support the requested model and reasoning effort",
                )));
            }
            rules::ModelReply::Propagate => reply?,
        }
        let response = self.set_effort(session, effort).await?;
        let result = super::acp::rpc_result("session/set_config_option", response)?;
        confirm_effort(&result, effort)
    }

    // formal: blocked — Send the selected model and effort to the exact attached session. | Serde JSON and Tokio ACP transport | Serialize the chosen model and effort and await the session/set_model frame. | hosted::acp::tests::settings_tests::live_settings_wait_for_all_runtime_acknowledgements_without_prompting
    pub(super) async fn set_model(
        &self,
        session: &str,
        model: &str,
        effort: ReasoningEffort,
    ) -> crate::Result<super::retained_json::JsonFrame> {
        self.call_prepared_frame(
            "session/set_model",
            &SettingsRequest::Model {
                session_id: session,
                model_id: ModelChoice(model, effort),
            },
            CALL_DEADLINE,
        )
        .await
    }

    // formal: blocked — Send the selected effort to the exact attached session. | Serde JSON and Tokio ACP transport | Serialize the reasoning_effort option and await the session/set_config_option frame. | hosted::acp::tests::settings_tests::live_settings_wait_for_all_runtime_acknowledgements_without_prompting
    pub(super) async fn set_effort(
        &self,
        session: &str,
        effort: ReasoningEffort,
    ) -> crate::Result<super::retained_json::JsonFrame> {
        self.call_prepared_frame(
            "session/set_config_option",
            &SettingsRequest::Effort {
                session_id: session,
                config_id: "reasoning_effort",
                value: effort.as_str(),
            },
            CALL_DEADLINE,
        )
        .await
    }
}

#[path = "acp_retained_instructions.rs"]
mod retained_instructions;

#[cfg(test)]
pub(super) use retained_instructions::legacy_instruction_resume_failed;

#[path = "acp_settings_support.rs"]
mod support;

#[cfg(test)]
#[path = "acp_settings_validation_tests.rs"]
mod validation_tests;
