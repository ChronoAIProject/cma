use super::acp::{Bridge, CALL_DEADLINE};
use crate::ingress_budget::diagnostic::text;
use crate::{AdapterError, PermissionLevel, ReasoningEffort};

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

// formal: blocked — Require the actual success object of the runtime mode setter.
pub(super) fn confirm_mode_ack(frame: &super::retained_json::JsonFrame) -> crate::Result<()> {
    if frame.is_object() {
        Ok(())
    } else {
        Err(AdapterError::Unavailable(text(
            "runtime did not acknowledge requested permission",
        )))
    }
}

// formal: blocked — Validate the selected effort in the acknowledged runtime reply.
pub(super) fn confirm_effort(
    frame: &super::retained_json::JsonFrame,
    effort: ReasoningEffort,
) -> crate::Result<()> {
    if frame
        .get("configOptions")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|options| {
            options.iter().any(|option| {
                option.get("id").and_then(serde_json::Value::as_str) == Some("reasoning_effort")
                    && option
                        .get("currentValue")
                        .and_then(serde_json::Value::as_str)
                        == Some(effort.as_str())
            })
        })
    {
        Ok(())
    } else {
        Err(AdapterError::Rejected(text(
            "runtime did not confirm requested reasoning effort",
        )))
    }
}

// formal: blocked — Validate the bounded model identifier using Rust string operations.
fn validate_model(model: &str) -> crate::Result<()> {
    if model.is_empty()
        || model.len() > 256
        || model.trim() != model
        || model.chars().any(char::is_control)
    {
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

    // formal: blocked — Apply acknowledged settings and optional instructions to the live session.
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

    // formal: blocked — Apply model, effort and permission through acknowledged runtime calls.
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

    // formal: blocked — Await the exact runtime model write and effort readback.
    async fn configure_model_and_effort(
        &self,
        session: &str,
        model: &str,
        effort: ReasoningEffort,
    ) -> crate::Result<()> {
        let response = self.set_model(session, model, effort).await?;
        super::acp::rpc_result("session/set_model", response).map_err(|error| match error {
            AdapterError::Rejected(_) => AdapterError::Unsupported(text(
                "runtime does not support the requested model and reasoning effort",
            )),
            other => other,
        })?;
        let response = self.set_effort(session, effort).await?;
        let result = super::acp::rpc_result("session/set_config_option", response)?;
        confirm_effort(&result, effort)
    }

    // formal: blocked — Send the selected model and effort to the exact attached session.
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

    // formal: blocked — Send the selected effort to the exact attached session.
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
