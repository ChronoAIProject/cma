//! Confirm retained owner instructions and repair a documented legacy reload.
use super::super::retained_json::{JsonFrame, JsonPools};
use super::rules::{
    instruction_acknowledged, instruction_decode, instruction_decoder, instruction_error_prefix,
    instruction_payload_allowed, instruction_support, legacy_instruction_error, InstructionAck,
    InstructionDecode, InstructionDecoder, InstructionError, InstructionInspection, InstructionRefusal,
    InstructionSupport, LEGACY_INSTRUCTIONS_PREFIX,
};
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
    // formal: blocked — Await the provider's support query through Tokio only after instruction_payload_allowed accepts. instruction_support requires the positive provider result. | hosted::acp_settings::validation_tests::acp_instruction_payload_checks_before_asking_the_provider
    pub(in crate::hosted) async fn validate_instructions(&self, prompt: &str) -> crate::Result<()> {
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

    // formal: blocked — Restore and confirm instructions independently of current model availability. | Tokio ACP transport | Await the instruction capability and application replies, and restore the held choices through the existing recovery route. | hosted::acp::tests::open_completion_tests::retained_resume::loaded_choices::loaded_model_catalogue_refusal_is_retried_once_then_owner_can_change_model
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

    // formal: blocked — Await ACP and reload effects through Tokio, compute the SHA-256 with sha2, and project Serde JSON into legacy_instruction_error and instruction_acknowledged. | hosted::acp::tests::settings_tests::legacy_instruction_recovery_loads_exact_thread_once_without_interrupting_or_writing_files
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

// formal: core — Use instruction_decoder to route the qualified suffix, then apply the actual typed result and exact decoded error shape. | hosted::acp_settings::rules::instruction_decode
pub(in crate::hosted) fn legacy_instruction_resume_failed(
    error: &AdapterError,
    pools: Option<&JsonPools>,
) -> crate::Result<bool> {
    let refusal = match error {
        AdapterError::Rejected(detail) => InstructionRefusal::Rejected(detail),
        _ => InstructionRefusal::Other,
    };
    let suffix = instruction_error_prefix(refusal)
        .and_then(|detail| detail.get(LEGACY_INSTRUCTIONS_PREFIX.len()..));
    let decoded = match instruction_decoder(suffix, pools) {
        InstructionDecoder::Pooled { pool, json } => {
            InstructionDecode::Pooled(pool.decode_with_failure(json.as_bytes()))
        }
        InstructionDecoder::Legacy { json } => {
            InstructionDecode::Legacy(serde_json::from_str(json).map(JsonFrame::legacy))
        }
        InstructionDecoder::Ignore => return Ok(false),
    };
    let value = match instruction_decode(decoded) {
        InstructionInspection::Inspect(value) => value,
        InstructionInspection::Ignore => return Ok(false),
        InstructionInspection::Unavailable => {
            // Apply may already have changed the file when inspection runs out of capacity.
            return Err(AdapterError::Unavailable(text(
                "pending Agent instructions recovery inspection at capacity",
            )));
        }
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
