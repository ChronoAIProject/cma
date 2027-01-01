//! Confirm retained owner instructions and repair a documented legacy reload.
use super::super::retained_json::{JsonFrame, JsonPools};
use super::rules::{
    instruction_acknowledged, instruction_error_prefix, instruction_payload_allowed,
    instruction_support, legacy_instruction_error, InstructionAck, InstructionError,
    InstructionRefusal, InstructionSupport, LEGACY_INSTRUCTIONS_PREFIX,
};
use super::{permission_mode, Bridge, SettingsRequest, CALL_DEADLINE};
use crate::ingress_budget::diagnostic::{text, OperationError as InstructionRecoveryError};
use crate::acp_settings::{ReloadInstructions, RetainedInstructions};
use crate::AdapterError;

impl Bridge {
    // formal: blocked — Reject an invalid prompt before querying the provider. | Tokio support probe | Await the provider's support query through Tokio only after instruction_payload_allowed accepts. instruction_support requires the positive provider result. | hosted::live::acp_settings::validation_tests::acp_instruction_payload_checks_before_asking_the_provider
    pub(in crate::hosted::live) async fn validate_instructions(&self, prompt: &str) -> crate::Result<()> {
        use crate::ConversationSettingsSupport;
        if !instruction_payload_allowed(prompt.as_bytes())
            || matches!(
                instruction_support(self.system_prompt_supported().await),
                InstructionSupport::Unsupported
            )
        {
            return Err(AdapterError::Unsupported(text(
                "this runtime cannot update Agent instructions; update the Sandbox when idle",
            )));
        }
        Ok(())
    }

    // formal: blocked — Restore and confirm instructions independently of current model availability. | Tokio ACP transport | Await the instruction capability and application replies, and restore the held choices through the existing recovery route. | hosted::live::acp::tests::open_completion_tests::retained_resume::loaded_choices::loaded_model_catalogue_refusal_is_retried_once_then_owner_can_change_model
    pub(in crate::hosted::live) async fn restore_restart_instructions(
        &self,
        session: &str,
        settings: &cma_sandbox_contract::RetainedAgentSettings,
        prompt: &str,
        retry_available: &mut bool,
    ) -> crate::Result<Option<cma_sandbox_contract::RetainedChoiceRestore>> {
        self.validate_instructions(prompt).await?;
        self.apply_instructions(session, prompt, async {
            self.restore_mode(session, permission_mode(settings.permission), None)
                .await?;
            self.restore_loaded_choices(session, settings, retry_available)
                .await
        })
        .await
    }

    // formal: blocked — Require the original digest and session through instruction recovery. | RPC, digest and recovery writes | Await ACP and reload effects through Tokio, compute the SHA-256 with sha2, and project Serde JSON into legacy_instruction_error and instruction_acknowledged. | hosted::live::acp::tests::settings_tests::legacy_instruction_recovery_loads_exact_thread_once_without_interrupting_or_writing_files
    pub(in crate::hosted::live) async fn apply_instructions<T: Send>(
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
        let reply = InstructionAck {
            applied: answer.get("applied").and_then(serde_json::Value::as_bool),
            session: answer.get("sessionId").and_then(serde_json::Value::as_str),
            digest: answer.get("sha256").and_then(serde_json::Value::as_str),
        };
        if !instruction_acknowledged(reply, session, &expected) {
            return Err(AdapterError::Rejected(text(
                "runtime did not confirm Agent instructions",
            )));
        }
        Ok(restored)
    }

    // formal: blocked — Recover a confirmed instruction write only for its idle conversation. | Retained refresh binding, tool JSON and reload RPC | Check idle identity before confirmation and immediately before loading. Confirm the exact prompt and session without a second source write. | hosted::live::acp::tests::settings_tests::legacy_instruction_recovery_loads_exact_thread_once_without_interrupting_or_writing_files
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

    // formal: blocked — Exclude a busy, changed or unsafe conversation from instruction recovery. | Async context observation and locked goal binding | Require the original idle session and refuse an unsafe present goal. Keep the identity-conflict category on refusal. | hosted::live::acp::tests::settings_tests::legacy_instruction_recovery_loads_exact_thread_once_without_interrupting_or_writing_files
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

    // formal: blocked — Resolve the original conversation working directory under the existing retained hint. | Paginated provider response and admitted JSON frame | Inspect only an exact session match. Keep the absolute path, byte and NUL guards and stop when the cursor is absent or repeated. | hosted::live::acp::tests::settings_tests::legacy_instruction_recovery_loads_exact_thread_once_without_interrupting_or_writing_files
    pub(in crate::hosted::live) async fn retained_instruction_session(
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

// formal: blocked — Recognize only the exact legacy post-write instruction error. | Admitted JSON and legacy refusal | Decode the actual rejected frame with the admitted JsonPools or Serde JSON. instruction_error_prefix and legacy_instruction_error select the exact method and shape. | hosted::live::acp_settings::validation_tests::acp_legacy_instruction_recovery_keeps_the_exact_method_and_error_shape
pub(in crate::hosted::live) fn legacy_instruction_resume_failed(
    error: &AdapterError,
    pools: Option<&JsonPools>,
) -> crate::Result<bool> {
    let refusal = match error {
        AdapterError::Rejected(detail) => InstructionRefusal::Rejected(detail),
        _ => InstructionRefusal::Other,
    };
    let Some(detail) = instruction_error_prefix(refusal) else {
        return Ok(false);
    };
    let Some(json) = detail.get(LEGACY_INSTRUCTIONS_PREFIX.len()..) else {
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
    let data = value.get("data").and_then(serde_json::Value::as_object);
    Ok(legacy_instruction_error(InstructionError {
        fields: value.as_object().map(|fields| fields.len()),
        code: value.get("code").and_then(serde_json::Value::as_i64),
        message: value.get("message").and_then(serde_json::Value::as_str),
        data_fields: data.map(|fields| fields.len()),
        details: data
            .and_then(|fields| fields.get("details"))
            .and_then(serde_json::Value::as_str),
    }))
}
