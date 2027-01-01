//! Refresh tools on an idle retained thread using pinned, existing ACP methods.
use crate::ingress_budget::diagnostic::text;
use std::sync::atomic::Ordering;

use super::acp::{Bridge, CALL_DEADLINE};
use cma_sandbox_adapter::hosted_context_goal_policy::{
    context_busy_observations, context_loaded_session_matches, context_local_ready, context_pending_prompt,
    context_readiness, context_receipt_allowed, context_refresh_admitted, context_refresh_identity_valid,
    context_remote_probe_allowed, ContextReadiness,
};
use crate::{AdapterError, PermissionLevel, ReasoningEffort};

#[derive(serde::Serialize)]
#[serde(untagged, rename_all_fields = "camelCase")]
pub(super) enum ContextRequest<'a> {
    Close {
        session_id: &'a str,
    },
    Load {
        session_id: &'a str,
        cwd: &'a str,
        mcp_servers: &'a serde_json::Value,
    },
}

#[path = "acp_context_refresh_mode.rs"]
mod mode;

struct RefreshRequest<'a> {
    session: &'a str,
    operation_sequence: u64,
    readiness_receipt: &'a str,
    guidance: &'a str,
    previous_guidance: &'a [String],
    model: &'a str,
    effort: ReasoningEffort,
    permission: PermissionLevel,
    working_directory: Option<&'a str>,
    service_origin: Option<&'a str>,
}

impl Bridge {
    // formal: blocked — Issue a readiness receipt from the current session and observed goal. | Tokio lock and runtime status driver | Apply context_readiness before any optional transport inspection. | hosted::acp::tests::context_refresh_tests::managed_context_unknown_or_native_goal_never_writes_or_closes_the_thread
    pub(super) async fn context_readiness_receipt(
        &self,
        sequence: u64,
        transport: bool,
    ) -> Option<String> {
        let session = self.session().await.ok()?;
        let busy = if sequence == 0 { None } else { Some(self.context_busy().await) };
        if !context_receipt_allowed(sequence, busy) {
            return None;
        }
        let binding = self.context_refresh.as_ref()?;
        let observed = self
            .context_goal
            .lock()
            .await
            .as_ref()
            .map(|goal| goal.is_safe_for(&session));
        match context_readiness(observed, transport) {
            ContextReadiness::Confirmed => {}
            ContextReadiness::InspectTransport => binding.transport_goal_absent(&session).await.ok()?,
            ContextReadiness::Refuse => return None,
        }
        binding.readiness_receipt(&session, sequence).await.ok()
    }

    /// Inspect only this attachment's local state. Receipt issuance and all
    /// runtime IO remain behind the caller's fresh admission checks.
    // formal: blocked — Read the locally retained readiness for the active session. | Tokio lock and current session read | Only forward the optional goal observation to the checked busy and exact safe-goal decision before returning the session; the goal read is deliberately skipped when busy. | hosted::acp::tests::context_refresh_tests::managed_context_busy_checks_every_pending_prompt
    pub(super) async fn context_readiness_session(&self) -> Option<String> {
        self.context_refresh.as_ref()?;
        let session = self.session().await.ok()?;
        let busy = self.context_busy().await;
        let safe = if busy {
            None
        } else {
            self.context_goal.lock().await.as_ref().map(|goal| goal.is_safe_for(&session))
        };
        if !context_local_ready(busy, safe) {
            return None;
        }
        Some(session)
    }

    // formal: blocked — Determine whether any original prompt or permission work is active. | Tokio locks, atomics and pending map | Observe each source only if earlier observations permit it, then supply every pending prompt flag to the checked fold and busy decision. | hosted::acp::tests::context_refresh_tests::managed_context_busy_checks_every_pending_prompt
    pub(super) async fn context_busy(&self) -> bool {
        let waiters = self.owned_prompt_waiters.load(Ordering::SeqCst);
        let orphaned = (waiters == 0)
            .then(|| self.orphaned_prompt_response.load(Ordering::SeqCst));
        let blocked = if orphaned == Some(false) {
            Some(!self.blocked.lock().await.is_empty())
        } else {
            None
        };
        let pending = if blocked == Some(false) {
            let guard = self.pending.lock().await;
            // Admitted correlation is bounded to 128 entries. Observe its complete
            // held roster without allocating uncharged transformation storage.
            let mut flags = [false; 128];
            let count = guard.values().count();
            let pending = if count <= flags.len() {
                for (flag, call) in flags.iter_mut().zip(guard.values()) {
                    *flag = call.prompt;
                }
                context_pending_prompt(&flags[..count])
            } else {
                // Legacy correlation predates the bounded ownership policy.
                let flags: Vec<_> = guard.values().map(|call| call.prompt).collect();
                context_pending_prompt(&flags)
            };
            Some(pending)
        } else {
            None
        };
        context_busy_observations(waiters, orphaned, blocked, pending)
    }

    pub(super) async fn observe_context_frame_goal(&self, frame: &super::retained_json::JsonFrame) {
        if let Some(observation) = super::context_goal::Observation::read(frame) {
            observation.record(&mut *self.context_goal.lock().await);
        }
    }

    #[cfg(test)]
    pub(super) async fn observe_context_goal(&self, session: &str, update: &serde_json::Value) {
        let frame = super::retained_json::JsonFrame::legacy(serde_json::json!({
            "params": {"sessionId": session, "update": update},
        }));
        self.observe_context_frame_goal(&frame).await;
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn refresh_context(
        &self,
        session: &str,
        operation_sequence: u64,
        readiness_receipt: &str,
        guidance: &str,
        previous_guidance: &[String],
        model: &str,
        effort: ReasoningEffort,
        permission: PermissionLevel,
        working_directory: Option<&str>,
        service_origin: Option<&str>,
    ) -> crate::Result<()> {
        self.refresh_context_with(
            RefreshRequest {
                session,
                operation_sequence,
                readiness_receipt,
                guidance,
                previous_guidance,
                model,
                effort,
                permission,
                working_directory,
                service_origin,
            },
            &mode::Legacy,
        )
        .await
    }

    pub(super) async fn drive_admitted(
        &self,
        input: crate::ConversationInput,
        updates: &super::update_relay::UpdateRelay,
    ) -> Result<(), crate::ingress_budget::diagnostic::OperationError> {
        let crate::ConversationInput::RefreshContext {
            service_origin,
            operation_sequence,
            readiness_receipt,
            previous_guidance,
            working_directory,
            guidance,
            model,
            reasoning_effort,
            permission,
        } = &input
        else {
            return self.drive(input, updates).await.map_err(Into::into);
        };
        let _session_storage = self.input_storage(&input)?;
        let session = self.session().await?;
        let policy =
            self.ingress
                .as_ref()
                .ok_or(crate::ingress_budget::AdmittedError::Unsupported(
                    "admitted refresh requires an ownership policy",
                ))?;
        self.refresh_context_with(
            RefreshRequest {
                session: &session,
                operation_sequence: *operation_sequence,
                readiness_receipt,
                guidance,
                previous_guidance,
                model,
                effort: *reasoning_effort,
                permission: *permission,
                working_directory: working_directory.as_deref(),
                service_origin: service_origin.as_deref(),
            },
            &mode::Admitted(policy),
        )
        .await?;
        self.recovering_context.store(0, Ordering::SeqCst);
        Ok(())
    }

    // formal: blocked — Refresh the original idle conversation only with its exact context identity. | Tokio locks, Serde JSON, existing provider context and ACP transport | Forward optional goal observations to the two checked busy gates without reading the goal while busy; use the checked path, model, optional probe and loaded-session decisions. | hosted::acp::tests::context_refresh_tests::managed_context_null_goal_loads_exact_thread_and_settings_after_file_ack
    async fn refresh_context_with<M: mode::Mode>(
        &self,
        request: RefreshRequest<'_>,
        mode: &M,
    ) -> Result<(), M::Error> {
        let RefreshRequest {
            session,
            operation_sequence: _,
            readiness_receipt: _,
            guidance: _,
            previous_guidance: _,
            model,
            effort,
            permission,
            working_directory,
            service_origin,
        } = request;
        let busy = self.context_busy().await;
        let safe = if busy {
            None
        } else {
            self.context_goal.lock().await.as_ref().map(|goal| goal.is_safe_for(session))
        };
        if !context_refresh_admitted(busy, safe) {
            return Err(AdapterError::OperationIdentityConflict(text(
                "conversation must settle before managed context refresh",
            ))
            .into());
        }
        let binding = self.context_refresh.as_ref().ok_or_else(|| {
            AdapterError::Unsupported(text("runtime has no retained context writer"))
        })?;
        let cwd = working_directory.unwrap_or_else(|| binding.cwd());
        if !context_refresh_identity_valid(cwd.as_bytes(), model.len()) {
            return Err(
                AdapterError::Unsupported(text("retained context identity is invalid")).into(),
            );
        }
        let transport = mode.prepare(binding, &request).await?;
        let service = service_origin.is_some();
        let goal_absent = if service { Some(self.context_goal.lock().await.is_none()) } else { None };
        if context_remote_probe_allowed(service, goal_absent) {
            mode.goal_absent(binding, session).await?;
        }
        let tools = binding.tools_frame_for_transport(transport.as_ref(), self.ingress.as_ref())?;
        mode.append(binding, &request).await?;
        // The native app-server retains MCP configuration for a live thread.
        // Unsubscribe first, then load its persisted ID. This neither stops the
        // sandbox process nor creates a new conversation or home.
        let refreshed = async {
            let busy = self.context_busy().await;
            let safe = if busy {
                None
            } else {
                self.context_goal.lock().await.as_ref().map(|goal| goal.is_safe_for(session))
            };
            if !context_refresh_admitted(busy, safe) {
                return Err(AdapterError::OperationIdentityConflict(text(
                    "conversation became busy before managed context reload",
                ))
                .into());
            }
            self.call_prepared(
                "session/close",
                &ContextRequest::Close {
                    session_id: session,
                },
                CALL_DEADLINE,
            )
            .await?;
            let loaded = self
                .load_retained_prepared(&ContextRequest::Load {
                    session_id: session,
                    cwd,
                    mcp_servers: &tools,
                })
                .await?;
            if !context_loaded_session_matches(
                session, loaded.get("sessionId").and_then(serde_json::Value::as_str)
            ) {
                return Err(AdapterError::Rejected(text(
                    "managed refresh loaded another conversation",
                ))
                .into());
            }
            self.configure_settings(session, model, effort, permission, None)
                .await?;
            if !self.matches_active_session(session).await? {
                return Err(AdapterError::Rejected(text(
                    "managed refresh changed conversation identity",
                ))
                .into());
            }
            if let Some(transport) = &transport {
                mode.confirm(binding, transport, &request).await?;
            }
            Ok(())
        }
        .await;
        refreshed.map_err(|_error: M::Error| {
            // Native MCP failures can echo descriptors carrying credentials.
            AdapterError::Unavailable(text("managed context refresh is not confirmed")).into()
        })
    }
}
