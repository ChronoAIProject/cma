//! Resume a durable thread without sending its transcript back into the opening socket.
use super::{AdapterError, Bridge, CurrentOpen, CALL_DEADLINE, RETAINED_HISTORY_IDLE_DEADLINE};
use crate::hosted::acp::rpc_result;
use crate::hosted::acp_handshake_rules::{
    confirmed_mode, missing_mode_session, mode_recovery, mode_repair_inputs, ModeConfirmation,
    ModeError,
};
use crate::hosted::acp_open_completion::{
    binding_digest_with_policy, HostedOpenCompletionProtocol, RetainedCompletion,
};
use crate::hosted::acp_settings::{confirm_mode_ack, SettingsRequest};
use crate::ingress_budget::diagnostic::text;
use serde_json::{json, Value};

pub(super) fn supports_resume(hello: &Value) -> bool {
    hello
        .pointer("/agentCapabilities/sessionCapabilities/resume")
        .is_some_and(|capability| capability.is_object() || capability.as_bool() == Some(true))
}

impl Bridge {
    pub(super) async fn restore_session(
        &self,
        session: &str,
        cwd: &str,
        servers: &[Value],
        resume: bool,
    ) -> crate::Result<()> {
        let params = || json!({"sessionId":session, "cwd":cwd, "mcpServers":servers});
        let reply = if resume {
            let frame = self
                .call_frame_within("session/resume", params(), RETAINED_HISTORY_IDLE_DEADLINE)
                .await?;
            // A method-not-found response proves no native resume ran. Never
            // repeat an ambiguous call, a provider rejection or a timeout.
            if frame.pointer("/error/code").and_then(Value::as_i64) == Some(-32601) {
                drop(frame);
                self.load_retained_session(params()).await?
            } else {
                rpc_result("session/resume", frame)?
            }
        } else {
            self.load_retained_session(params()).await?
        };
        if reply
            .get("sessionId")
            .is_some_and(|id| id.as_str() != Some(session))
        {
            return Err(AdapterError::Rejected(text(
                "runtime resumed a different conversation",
            )));
        }
        Ok(())
    }

    // A disconnected first attachment may already have installed the owner
    // tools. Do not close the exact bound session or an operation still opening.
    pub(super) async fn reopened_session(
        &self,
        protocol: HostedOpenCompletionProtocol,
        session: &str,
        cwd: &str,
        servers: &[Value],
    ) -> crate::Result<(
        Option<(HostedOpenCompletionProtocol, RetainedCompletion)>,
        bool,
    )> {
        let digest = binding_digest_with_policy(cwd, servers, self.ingress.as_ref())?;
        match self.current_open_completion(protocol, &digest).await? {
            CurrentOpen::InFlight => Err(AdapterError::Unavailable(text(
                "a retained conversation is still opening",
            ))),
            CurrentOpen::Adopt(id) if id == session => {
                let receipt = self
                    .read_open_completion(protocol, session, &digest)
                    .await?;
                Ok((Some((protocol, receipt)), false))
            }
            CurrentOpen::Adopt(_) => Err(AdapterError::Rejected(text(
                "runtime holds a different conversation",
            ))),
            CurrentOpen::Empty => Ok((None, true)),
            CurrentOpen::Legacy => Ok((None, false)),
            CurrentOpen::Unproven => Err(AdapterError::Rejected(text(
                "runtime open cannot be identified",
            ))),
        }
    }

    // formal: blocked — Confirm the runtime mode and report whether recovery loaded the session. | Serde JSON and Tokio ACP calls | Use hosted::acp_handshake_rules::mode_repair_inputs and hosted::acp_handshake_rules::missing_mode_session before the current-open read, hosted::acp_handshake_rules::mode_recovery on that reply, and hosted::acp_handshake_rules::confirmed_mode after acknowledgement. | interrupted_initialize_restores_only_the_exact_missing_idle_session_once
    pub(in crate::hosted) async fn restore_mode(
        &self,
        session: &str,
        mode: &str,
        repair: Option<(HostedOpenCompletionProtocol, &str, &[Value])>,
    ) -> crate::Result<bool> {
        let params = SettingsRequest::Mode {
            session_id: session,
            mode_id: mode,
        };
        let frame = self
            .call_prepared_frame("session/set_mode", &params, CALL_DEADLINE)
            .await?;
        if let Some(((protocol, cwd, servers), error)) =
            mode_repair_inputs(repair, frame.get("error"))
        {
            let _storage = super::identity::json_storage(self.ingress.as_ref(), &session)?;
            let data = error.get("data");
            let error = ModeError {
                error_fields: error.as_object().map(serde_json::Map::len),
                code: error.get("code").and_then(Value::as_i64),
                message: error.get("message").and_then(Value::as_str),
                data_fields: data.and_then(Value::as_object).map(serde_json::Map::len),
                details: data
                    .and_then(|data| data.get("details"))
                    .and_then(Value::as_str),
            };
            if !missing_mode_session(error, &format!("Session {session} not found")) {
                return confirmed_mode(
                    ModeConfirmation::InitialReply,
                    rpc_result("session/set_mode", frame)
                        .and_then(|result| confirm_mode_ack(&result)),
                );
            }
            let digest = binding_digest_with_policy(cwd, servers, self.ingress.as_ref())?;
            let confirmation =
                mode_recovery(&self.current_open_completion(protocol, &digest).await?);
            if let ModeConfirmation::AfterReload = confirmation {
                drop(frame);
                self.restore_session(session, cwd, servers, true).await?;
                let result = self
                    .call_prepared("session/set_mode", &params, CALL_DEADLINE)
                    .await?;
                return confirmed_mode(confirmation, confirm_mode_ack(&result));
            }
        }
        confirmed_mode(
            ModeConfirmation::InitialReply,
            rpc_result("session/set_mode", frame).and_then(|result| confirm_mode_ack(&result)),
        )
    }
}
