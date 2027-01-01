//! Refresh tools on an idle retained thread using pinned, existing ACP methods.
use crate::ingress_budget::diagnostic::text;
use std::sync::atomic::Ordering;

use super::acp::{Bridge, CALL_DEADLINE};
use crate::hosted_context_goal_policy::{
    context_busy_observations, context_local_ready, context_pending_prompt,
    context_readiness, context_receipt_allowed, context_refresh_refusal,
    ContextReadiness, RefreshError,
};
use crate::{AdapterError, PermissionLevel, ReasoningEffort};

pub(super) use crate::hosted_acp_context_refresh::ContextRequest;
use crate::hosted_acp_context_refresh::{self as owner, RefreshIo, RefreshRefusal};
#[path = "acp_context_refresh_mode_caller.rs"]
mod mode;

use crate::hosted_context_refresh_mode::RefreshRequest;

impl Bridge {
    // formal: blocked — Issue a readiness receipt from the current session and observed goal. | Tokio lock and runtime status driver | Apply context_readiness before any optional transport inspection. | hosted::live::acp::tests::context_refresh_tests::managed_context_unknown_or_native_goal_never_writes_or_closes_the_thread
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
    // formal: blocked — Read the locally retained readiness for the active session. | Tokio lock and current session read | Only forward the optional goal observation to the checked busy and exact safe-goal decision before returning the session; the goal read is deliberately skipped when busy. | hosted::live::acp::tests::context_refresh_tests::managed_context_busy_checks_every_pending_prompt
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

    // formal: blocked — Determine whether any original prompt or permission work is active. | Tokio locks, atomics and pending map | Observe each source only if earlier observations permit it, then supply every pending prompt flag to the checked fold and busy decision. | hosted::live::acp::tests::context_refresh_tests::managed_context_busy_checks_every_pending_prompt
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

    // formal: blocked — Retain the exact parsed session goal observation when present. | Serde JSON and Tokio state lock | Apply the original checked context goal parser and record its observation under the held lock. | hosted::live::acp::tests::context_refresh_tests::managed_context_unknown_or_native_goal_never_writes_or_closes_the_thread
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
    // formal: no decision — Forward the original retained refresh request and legacy mode.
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

    // formal: blocked — Route the actual RefreshContext input under its existing admission. | Wire ConversationInput and counted session owner | Keep its original session and input storage, and use the checked retained refresh driver before clearing the flag. | hosted::live::acp::tests::context_refresh_tests::managed_context_null_goal_loads_exact_thread_and_settings_after_file_ack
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

    // formal: blocked — Refresh the original idle conversation only with its exact context identity. | Tokio locks, Serde JSON, existing provider context and ACP transport | Forward optional goal observations to the two checked busy gates without reading the goal while busy; use the checked path, model, optional probe and loaded-session decisions. | hosted::live::acp::tests::context_refresh_tests::managed_context_null_goal_loads_exact_thread_and_settings_after_file_ack
    async fn refresh_context_with<M>(
        &self,
        request: RefreshRequest<'_>,
        mode: &M,
    ) -> Result<(), M::Error>
    where
        M: mode::Mode<
            Binding = super::managed_context::HostedContextRefresh,
            Transport = super::managed_context::transport::ToolTransport,
        >,
        M::Error: From<AdapterError>,
    {
        owner::refresh(self, request, mode).await
    }
}

impl RefreshIo for Bridge {
    type Binding = super::managed_context::HostedContextRefresh;
    type Transport = super::managed_context::transport::ToolTransport;
    type Frame = super::retained_json::JsonFrame;
    type Error = AdapterError;

    // formal: no decision — Forward the existing busy observation.
    async fn busy(&self) -> bool { self.context_busy().await }

    // formal: blocked — Observe the optional held goal for the actual session. | Tokio state lock | Apply the original checked session and safety decision to the observed goal. | hosted::live::acp::tests::context_refresh_tests::managed_context_unknown_or_native_goal_never_writes_or_closes_the_thread
    async fn safe_goal(&self, session: &str) -> Option<bool> {
        self.context_goal.lock().await.as_ref().map(|goal| goal.is_safe_for(session))
    }

    // formal: no decision — Return the observed absence tag of the held goal.
    async fn goal_absent(&self) -> bool { self.context_goal.lock().await.is_none() }

    // formal: no decision — Borrow the original retained context binding.
    fn binding(&self) -> Option<&Self::Binding> { self.context_refresh.as_ref() }
    // formal: no decision — Borrow the original retained working path.
    fn cwd(binding: &Self::Binding) -> &str { binding.cwd() }

    // formal: no decision — Forward the same binding, transport and original policy to the tool encoder.
    fn tools(&self, binding: &Self::Binding, transport: Option<&Self::Transport>) -> crate::Result<Self::Frame> {
        binding.tools_frame_for_transport(transport, self.ingress.as_ref())
    }

    // formal: blocked — Submit the original close request for this retained session. | Authenticated RPC | Keep the original fixed operation and await its outcome. | hosted::live::acp::tests::context_refresh_tests::managed_context_null_goal_loads_exact_thread_and_settings_after_file_ack
    async fn close(&self, request: &ContextRequest<'_>) -> crate::Result<()> {
        self.call_prepared("session/close", request, CALL_DEADLINE).await.map(|_| ())
    }

    // formal: no decision — Forward the exact prepared retained load request.
    async fn load(&self, request: &ContextRequest<'_>) -> crate::Result<Self::Frame> {
        self.load_retained_prepared(request).await
    }

    // formal: no decision — Forward the original session, model, effort and permission.
    async fn settings(&self, session: &str, model: &str, effort: ReasoningEffort, permission: PermissionLevel)
        -> crate::Result<()> {
        self.configure_settings(session, model, effort, permission, None).await
    }

    // formal: no decision — Delegate the exact original active session check.
    async fn active_session_matches(&self, session: &str) -> crate::Result<bool> {
        self.matches_active_session(session).await
    }

    // formal: blocked — Render the fixed category and text from the checked refresh refusal. | Bounded diagnostic string | Preserve the exact cause selected by context_refresh_refusal in its original error variant. | hosted::live::acp_context_refresh::refresh_refusal_preserves_every_original_error
    fn refusal(reason: RefreshRefusal) -> AdapterError {
        match context_refresh_refusal(reason) {
            RefreshError::Conflict(reason) => AdapterError::OperationIdentityConflict(text(reason)),
            RefreshError::Unsupported(reason) => AdapterError::Unsupported(text(reason)),
            RefreshError::Rejected(reason) => AdapterError::Rejected(text(reason)),
            RefreshError::Unavailable(reason) => AdapterError::Unavailable(text(reason)),
        }
    }
}

#[cfg(test)]
#[test]
fn refresh_refusal_preserves_every_original_error() {
    for (reason, expected) in [
        (RefreshRefusal::Busy, AdapterError::OperationIdentityConflict("conversation must settle before managed context refresh".into())),
        (RefreshRefusal::MissingWriter, AdapterError::Unsupported("runtime has no retained context writer".into())),
        (RefreshRefusal::InvalidIdentity, AdapterError::Unsupported("retained context identity is invalid".into())),
        (RefreshRefusal::ReloadBusy, AdapterError::OperationIdentityConflict("conversation became busy before managed context reload".into())),
        (RefreshRefusal::LoadedDifferentSession, AdapterError::Rejected("managed refresh loaded another conversation".into())),
        (RefreshRefusal::ActiveSessionChanged, AdapterError::Rejected("managed refresh changed conversation identity".into())),
        (RefreshRefusal::Unconfirmed, AdapterError::Unavailable("managed context refresh is not confirmed".into())),
    ] {
        assert_eq!(<Bridge as RefreshIo>::refusal(reason), expected);
    }
}
