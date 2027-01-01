use super::acp::{Bridge, CALL_DEADLINE};
use super::retained_json::JsonFrame;
use crate::ingress_budget::diagnostic::{text, OperationError as InstructionRecoveryError};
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
        mode_id: &'static str,
    },
    Instructions {
        action: &'static str,
        session_id: &'a str,
        system_prompt: &'a str,
    },
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct RetainedInstructions<'a> {
    session_id: &'a str,
    cwd: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    additional_directories: Option<&'a serde_json::Value>,
}

#[derive(serde::Serialize)]
struct ReloadInstructions<'a> {
    #[serde(flatten)]
    session: &'a serde_json::Value,
    #[serde(rename = "mcpServers")]
    tools: &'a serde_json::Value,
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

// formal: no decision — Project each permission tag to its ACP identifier.
pub(super) fn permission_mode(permission: PermissionLevel) -> &'static str {
    match permission {
        PermissionLevel::Guarded => "read-only",
        PermissionLevel::Autonomous => "agent-full-access",
    }
}

// formal: blocked — Require the success object of the acknowledged mode RPC. | Serde JSON | Observe the real response shape and preserve the unavailable diagnostic. | hosted::acp::tests::settings_tests::acp_mode_ack_requires_a_result_object
pub(super) fn confirm_mode_ack(result: &super::retained_json::JsonFrame) -> crate::Result<()> {
    if result.is_object() {
        Ok(())
    } else {
        Err(AdapterError::Unavailable(text(
            "runtime did not acknowledge requested permission",
        )))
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

    // formal: blocked — Apply acknowledged settings through the live provider. | Tokio ACP transport | Await settings and the optional exact instruction acknowledgment before clearing the deferred permission. | hosted::acp::tests::settings_tests::instruction_update_requires_exact_native_thread_and_content_acknowledgement
    pub(super) async fn configure_settings(
        &self,
        session: &str,
        model: &str,
        effort: ReasoningEffort,
        permission: PermissionLevel,
        system_prompt: Option<&str>,
    ) -> crate::Result<()> {
        if model.is_empty()
            || model.len() > 256
            || model.trim() != model
            || model.chars().any(char::is_control)
        {
            return Err(AdapterError::Unsupported(text(
                "invalid conversation model",
            )));
        }
        if let Some(prompt) = system_prompt {
            use crate::ConversationSettingsSupport;
            if prompt.len() > 32 * 1024
                || prompt.contains('\0')
                || !self.system_prompt_supported().await
            {
                return Err(AdapterError::Unsupported(text(
                    "this runtime cannot update Agent instructions; update the Sandbox when idle",
                )));
            }
        }
        self.configure_choices(session, model, effort, permission)
            .await?;
        if let Some(prompt) = system_prompt {
            use sha2::{Digest, Sha256};
            let request = SettingsRequest::Instructions {
                action: "apply",
                session_id: session,
                system_prompt: prompt,
            };
            let answer = match self
                .call_prepared("cma/agent-instructions", &request, CALL_DEADLINE)
                .await
            {
                Err(error)
                    if legacy_instruction_resume_failed(
                        &error,
                        self.json_pools.as_ref().filter(|_| self.ingress.is_some()),
                    )? =>
                {
                    let recovered = async {
                        self.reload_failed_instructions(session, prompt).await?;
                        self.configure_choices(session, model, effort, permission)
                            .await?;
                        // Replay the same absolute desired value once, under
                        // the original operation and runtime identity.
                        self.call_prepared("cma/agent-instructions", &request, CALL_DEADLINE)
                            .await
                            .map_err(InstructionRecoveryError::from)
                    }
                    .await;
                    // The first apply already changed the file. No subsequent
                    // refusal can be classified as a pre-write failure.
                    recovered.map_err(|error: InstructionRecoveryError| {
                        crate::ingress_budget::diagnostic::make_preserving_category(
                            AdapterError::Unavailable,
                            format_args!("pending Agent instructions are not confirmed: {error}"),
                        )
                    })?
                }
                result => result?,
            };
            let _digest_storage = self
                .ingress
                .as_ref()
                .map(|policy| {
                    policy.reserve(
                        crate::ingress_budget::IngressClass::Data,
                        crate::ingress_budget::AllocationPlan::new(
                            "instruction confirmation digest",
                            &[3 * 64],
                        )?,
                    )
                })
                .transpose()?;
            let expected = format!("{:x}", Sha256::digest(prompt.as_bytes()));
            if answer.get("applied").and_then(serde_json::Value::as_bool) != Some(true)
                || answer.get("sessionId").and_then(serde_json::Value::as_str) != Some(session)
                || answer.get("sha256").and_then(serde_json::Value::as_str)
                    != Some(expected.as_str())
            {
                return Err(AdapterError::Rejected(text(
                    "runtime did not confirm Agent instructions",
                )));
            }
        }
        self.defer_attach_permission(None).await;
        Ok(())
    }

    // formal: blocked — Apply model, effort and permission through acknowledged runtime calls. | Tokio ACP transport | Await the model and effort acknowledgments before requesting permission on the same session. | hosted::acp::tests::settings_tests::live_settings_wait_for_all_runtime_acknowledgements_without_prompting
    async fn configure_choices(
        &self,
        session: &str,
        model: &str,
        effort: ReasoningEffort,
        permission: PermissionLevel,
    ) -> crate::Result<()> {
        // Use acknowledged requests; a successful channel write means all three
        // settings were accepted. An uncertain/partial result closes the writer
        // and the durable desired settings are reapplied before reattachment.
        // The pinned codex-acp 1.4.0 legacy model method requires the combined
        // model[effort] form and validates both before changing session state.
        self.call_prepared(
            "session/set_model",
            &SettingsRequest::Model {
                session_id: session,
                model_id: ModelChoice(model, effort),
            },
            CALL_DEADLINE,
        )
        .await
        .map_err(|error| match error {
            // The pinned method validates the full model/effort pair before its
            // single state change. A JSON-RPC refusal has no configuration effect.
            AdapterError::Rejected(_) => AdapterError::Unsupported(text(
                "runtime does not support the requested model and reasoning effort",
            )),
            other => other,
        })?;
        let response = self
            .call_prepared(
                "session/set_config_option",
                &SettingsRequest::Effort {
                    session_id: session,
                    config_id: "reasoning_effort",
                    value: effort.as_str(),
                },
                CALL_DEADLINE,
            )
            .await?;
        let confirmed = response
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
            });
        if !confirmed {
            return Err(AdapterError::Rejected(text(
                "runtime did not confirm requested reasoning effort",
            )));
        }
        let mode = permission_mode(permission);
        let result = self
            .call_prepared(
                "session/set_mode",
                &SettingsRequest::Mode {
                    session_id: session,
                    mode_id: mode,
                },
                CALL_DEADLINE,
            )
            .await?;
        confirm_mode_ack(&result)
    }

    async fn reload_failed_instructions(
        &self,
        session: &str,
        prompt: &str,
    ) -> Result<(), InstructionRecoveryError> {
        self.require_instruction_recovery_idle(session).await?;
        let binding = self.context_refresh.as_ref().ok_or_else(|| {
            AdapterError::Unsupported(text("runtime has no retained instructions identity"))
        })?;
        if let Some(policy) = &self.ingress {
            binding
                .confirm_instructions_admitted(prompt, policy)?
                .await?;
        } else {
            binding.confirm_instructions(prompt).await?;
        }
        let parameters = self.retained_instruction_session(session).await?;
        let tools = binding.tools_frame(self.ingress.as_ref())?;
        self.require_instruction_recovery_idle(session).await?;
        // This exact legacy failure occurs after the native idle check, atomic
        // instruction write and native unsubscribe, before resume can start.
        // Load the same persisted thread with full bound MCP definitions. Never
        // close/cancel here: recovery must not interrupt unrelated native work.
        let loaded = self
            .load_retained_prepared(&ReloadInstructions {
                session: &parameters,
                tools: &tools,
            })
            .await?;
        if loaded
            .get("sessionId")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|id| id != session)
            || !self.matches_active_session(session).await?
        {
            return Err(AdapterError::Rejected(text(
                "instructions recovery changed conversation identity",
            ))
            .into());
        }
        Ok(())
    }

    async fn require_instruction_recovery_idle(&self, session: &str) -> crate::Result<()> {
        if self.context_busy().await
            || !self.matches_active_session(session).await?
            || self
                .context_goal
                .lock()
                .await
                .as_ref()
                .is_some_and(|goal| !goal.is_safe_for(session))
        {
            return Err(AdapterError::OperationIdentityConflict(text(
                "conversation must settle before instructions can recover",
            )));
        }
        Ok(())
    }

    pub(super) async fn retained_instruction_session(
        &self,
        session: &str,
    ) -> crate::Result<JsonFrame> {
        let mut cursor = None::<JsonFrame>;
        for _ in 0..8 {
            let page = self
                .call_prepared(
                    "session/list",
                    &SettingsRequest::List {
                        cursor: cursor.as_ref().and_then(|cursor| cursor.as_str()),
                    },
                    CALL_DEADLINE,
                )
                .await?;
            if let Some(found) = page
                .get("sessions")
                .and_then(serde_json::Value::as_array)
                .and_then(|sessions| {
                    sessions.iter().find(|value| {
                        value.get("sessionId").and_then(serde_json::Value::as_str) == Some(session)
                    })
                })
            {
                let cwd = found
                    .get("cwd")
                    .and_then(serde_json::Value::as_str)
                    .filter(|cwd| cwd.starts_with('/') && cwd.len() <= 4096 && !cwd.contains('\0'))
                    .ok_or_else(|| {
                        AdapterError::Rejected(text("retained instructions directory unavailable"))
                    })?;
                return JsonFrame::prepare(
                    &RetainedInstructions {
                        session_id: session,
                        cwd,
                        additional_directories: found.get("additionalDirectories"),
                    },
                    self.ingress.as_ref(),
                );
            }
            let next = page.get("nextCursor").and_then(serde_json::Value::as_str);
            if next.is_none() || next == cursor.as_ref().and_then(|cursor| cursor.as_str()) {
                break;
            }
            cursor = next
                .map(|next| JsonFrame::prepare(&next, self.ingress.as_ref()))
                .transpose()?;
        }
        Err(AdapterError::Rejected(text(
            "pending instructions conversation was not found",
        )))
    }
}

pub(super) fn legacy_instruction_resume_failed(
    error: &AdapterError,
    pools: Option<&super::retained_json::JsonPools>,
) -> crate::Result<bool> {
    let AdapterError::Rejected(detail) = error else {
        return Ok(false);
    };
    let Some(json) = detail.strip_prefix("cma/agent-instructions: ") else {
        return Ok(false);
    };
    let value = match pools {
        Some(pools) => match pools.decode(json.as_bytes()) {
            Ok(value) => value,
            Err(AdapterError::Rejected(_)) => return Ok(false),
            // Apply may already have changed the file. Capacity cannot turn
            // this uncertain result into a pre-write refusal.
            Err(_) => {
                return Err(AdapterError::Unavailable(text(
                    "pending Agent instructions recovery inspection at capacity",
                )));
            }
        },
        None => match serde_json::from_str(json) {
            Ok(value) => JsonFrame::legacy(value),
            Err(_) => return Ok(false),
        },
    };
    Ok(value.as_object().is_some_and(|fields| fields.len() == 3)
        && value.get("code").and_then(serde_json::Value::as_i64) == Some(-32603)
        && value.get("message").and_then(serde_json::Value::as_str) == Some("Internal error")
        && value
            .get("data")
            .and_then(serde_json::Value::as_object)
            .is_some_and(|data| {
                data.len() == 1
                    && data.get("details").and_then(serde_json::Value::as_str)
                        == Some("Cannot read properties of undefined (reading 'replace')")
            }))
}

#[path = "acp_settings_support_bridge.rs"]
mod support;
