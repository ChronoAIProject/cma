//! Confirm retained owner instructions and repair a documented legacy reload.
use super::super::retained_json::{JsonFrame, JsonPools};
use super::{permission_mode, Bridge, SettingsRequest, CALL_DEADLINE};
use crate::ingress_budget::diagnostic::{text, OperationError as InstructionRecoveryError};
use crate::AdapterError;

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

impl Bridge {
    // formal: blocked — Check runtime support and the bounded instruction payload.
    pub(in crate::hosted) async fn validate_instructions(&self, prompt: &str) -> crate::Result<()> {
        use crate::ConversationSettingsSupport;
        if prompt.len() > 32 * 1024
            || prompt.contains('\0')
            || !self.system_prompt_supported().await
        {
            return Err(AdapterError::Unsupported(text(
                "this runtime cannot update Agent instructions; update the Sandbox when idle",
            )));
        }
        Ok(())
    }

    // formal: blocked — Restore and confirm instructions independently of current model availability.
    pub(in crate::hosted) async fn restore_restart_instructions(
        &self,
        session: &str,
        settings: &crate::RetainedAgentSettings,
        prompt: &str,
        retry_available: &mut bool,
    ) -> crate::Result<Option<crate::RetainedChoiceRestore>> {
        self.validate_instructions(prompt).await?;
        self.apply_instructions(session, prompt, async {
            self.restore_mode(session, permission_mode(settings.permission), None)
                .await?;
            self.restore_loaded_choices(session, settings, retry_available)
                .await
        })
        .await
    }

    // formal: blocked — Verify the applied instructions and repair the documented legacy reload once.
    pub(in crate::hosted) async fn apply_instructions<T: Send>(
        &self,
        session: &str,
        prompt: &str,
        restore_choices: impl std::future::Future<Output = crate::Result<T>> + Send,
    ) -> crate::Result<Option<T>> {
        use sha2::{Digest, Sha256};
        let request = SettingsRequest::Instructions {
            action: "apply",
            session_id: session,
            system_prompt: prompt,
        };
        let (answer, restored) = match self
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
                    let restored = restore_choices.await?;
                    // Replay the same absolute desired value once, under
                    // the original operation and runtime identity.
                    let confirmed = self
                        .call_prepared("cma/agent-instructions", &request, CALL_DEADLINE)
                        .await?;
                    Ok((confirmed, Some(restored)))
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
            result => (result?, None),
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
            || answer.get("sha256").and_then(serde_json::Value::as_str) != Some(expected.as_str())
        {
            return Err(AdapterError::Rejected(text(
                "runtime did not confirm Agent instructions",
            )));
        }
        Ok(restored)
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

    pub(in crate::hosted) async fn retained_instruction_session(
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

pub(in crate::hosted) fn legacy_instruction_resume_failed(
    error: &AdapterError,
    pools: Option<&JsonPools>,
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
