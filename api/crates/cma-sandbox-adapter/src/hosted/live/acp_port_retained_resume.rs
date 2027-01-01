//! Resume a durable thread without sending its transcript back into the opening socket.
use super::{AdapterError, Bridge, CurrentOpen, CALL_DEADLINE, RETAINED_HISTORY_IDLE_DEADLINE};
use crate::hosted::live::acp::rpc_result;
use crate::hosted::live::acp_open_completion::{
    binding_digest_with_policy, HostedOpenCompletionProtocol, RetainedCompletion,
};
use crate::hosted::live::acp_settings::confirm_mode_ack;
use crate::ingress_budget::diagnostic::text;
use crate::acp_evidence as rules;
use serde_json::{json, Value};

// formal: blocked — Recognize only the nested runtime resume capability. | Serde JSON pointer and heterogeneous value | Accept the exact capability as an object or literal true. A missing member or a string spelling of true is insufficient. | hosted::live::acp_handshake::retained::resume_capability_needs_an_explicit_true_or_an_object_at_the_exact_path
pub(super) fn supports_resume(hello: &Value) -> bool {
    hello
        .pointer("/agentCapabilities/sessionCapabilities/resume")
        .is_some_and(|capability| capability.is_object() || capability.as_bool() == Some(true))
}

impl Bridge {
    // formal: blocked — Restore the retained conversation without choosing a different identity. | RPC and history idle deadline | Give restore the original session, workspace, server order, response converter and missing-method load fallback. | hosted::live::acp::tests::open_completion_tests::retained_resume::resume_only_falls_back_when_the_method_is_absent
    pub(super) async fn restore_session(
        &self,
        session: &str,
        cwd: &str,
        servers: &[Value],
        resume: bool,
    ) -> crate::Result<()> {
        let params = || json!({"sessionId":session, "cwd":cwd, "mcpServers":servers});
        crate::acp_retained_resume::restore(
            session,
            resume,
            || self.call_frame_within("session/resume", params(), RETAINED_HISTORY_IDLE_DEADLINE),
            || self.load_retained_session(params()),
            |frame| rpc_result("session/resume", frame),
            || AdapterError::Rejected(text("runtime resumed a different conversation")),
        )
        .await
    }

    // A disconnected first attachment may already have installed the owner
    // tools. Do not close the exact bound session or an operation still opening.
    // formal: blocked — Distinguish confirmed, missing, busy and unprovable native ownership. | Binding digest, authenticated completion receipt and runtime RPC | Use route_session on the exact ID. Obtain a challenge-bound proof before adoption. Only an empty current set authorizes a new binding. | hosted::live::acp::tests::open_completion_tests::retained_resume::reopened_bridge_never_closes_a_still_opening_session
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
            CurrentOpen::Adopt(id) if rules::route_session(&id, session) => {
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

    // formal: blocked — Require a positive runtime acknowledgement for the exact mode. | Serde JSON and Tokio ACP transport | Check the exact missing-session reply before reading current open, restoring an idle session and awaiting the mode acknowledgement. | hosted::live::acp::tests::open_completion_tests::retained_resume::interrupted_initialize_restores_only_the_exact_missing_idle_session_once
    pub(in crate::hosted::live) async fn restore_mode(
        &self,
        session: &str,
        mode: &str,
        repair: Option<(HostedOpenCompletionProtocol, &str, &[Value])>,
    ) -> crate::Result<()> {
        let params = || json!({"sessionId":session, "modeId":mode});
        let frame = self
            .call_frame_within("session/set_mode", params(), CALL_DEADLINE)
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
                    .and_then(|result| confirm_mode_ack(&result));
            }
            let digest = binding_digest_with_policy(cwd, servers, self.ingress.as_ref())?;
            if matches!(
                self.current_open_completion(protocol, &digest).await?,
                CurrentOpen::Empty
            ) {
                drop(frame);
                self.restore_session(session, cwd, servers, true).await?;
                let result = self.call("session/set_mode", params()).await?;
                return confirm_mode_ack(&result);
            }
        }
        rpc_result("session/set_mode", frame).and_then(|result| confirm_mode_ack(&result))
    }
}

#[test]
fn resume_capability_needs_an_explicit_true_or_an_object_at_the_exact_path() {

    for (value, expected) in [
        (json!(true), true),
        (json!({}), true),
        (json!({"mode": "native"}), true),
        (json!(false), false),
        (json!("true"), false),
        (json!([true]), false),
        (json!(1), false),
        (json!(null), false),
    ] {
        let hello = json!({"agentCapabilities":{"sessionCapabilities":{"resume":value}}});
        assert_eq!(supports_resume(&hello), expected);
    }
    assert!(!supports_resume(&json!({"agentCapabilities":{"resume":true}})));
}
