//! Resume a durable thread without sending its transcript back into the opening socket.
use super::{AdapterError, Bridge, CurrentOpen, CALL_DEADLINE, RETAINED_HISTORY_IDLE_DEADLINE};
use crate::hosted::acp::rpc_result;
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

    // formal: blocked — Confirm the runtime mode and report if an exact recovery loaded the session.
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
        if let Some((protocol, cwd, servers)) = repair.filter(|_| frame.get("error").is_some()) {
            let _storage = super::identity::json_storage(self.ingress.as_ref(), &session)?;
            if frame.get("error")
                != Some(&json!({
                    "code": -32603, "message": "Internal error",
                    "data": {"details": format!("Session {session} not found")}
                }))
            {
                return rpc_result("session/set_mode", frame)
                    .and_then(|result| confirm_mode_ack(&result))
                    .map(|()| false);
            }
            let digest = binding_digest_with_policy(cwd, servers, self.ingress.as_ref())?;
            if matches!(
                self.current_open_completion(protocol, &digest).await?,
                CurrentOpen::Empty
            ) {
                drop(frame);
                self.restore_session(session, cwd, servers, true).await?;
                let result = self
                    .call_prepared("session/set_mode", &params, CALL_DEADLINE)
                    .await?;
                confirm_mode_ack(&result)?;
                return Ok(true);
            }
        }
        rpc_result("session/set_mode", frame)
            .and_then(|result| confirm_mode_ack(&result))
            .map(|()| false)
    }
}
