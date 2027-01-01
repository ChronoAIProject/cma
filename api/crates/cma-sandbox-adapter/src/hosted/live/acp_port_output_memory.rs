//! Own raw payload and queue-node reservations through their actual lifetime.

use std::sync::{Arc, OnceLock};

use crate::ingress_budget::diagnostic::text;
use crate::ingress_budget::{IngressBudget, IngressReservation};
use serde::Deserialize;
use tokio::sync::Semaphore;

use crate::{AdapterError, ConversationUpdate};

#[path = "retained_output_identity.rs"]
mod retained_output_identity;
use retained_output_identity::{session_id_refusal, SessionIdCheck};

use crate::retained_metadata_receipt;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::hosted::live) struct OutputCapability {
    version: u32,
    stream_id: uuid::Uuid,
}

impl OutputCapability {
    // formal: core — Admit the decoded version and original UUID through the proved capability rule. | acp_evidence::output_capability
    pub(in crate::hosted::live) fn validate(self) -> crate::Result<uuid::Uuid> {
        if !crate::acp_evidence::output_capability(self.version, self.stream_id.as_u128()) {
            return Err(AdapterError::Rejected(text(
                "unsupported runtime output acknowledgement",
            )));
        }
        Ok(self.stream_id)
    }
}

pub(in crate::hosted::live) struct HeldOutput {
    pub(in crate::hosted::live) cursor: u64,
    pub(in crate::hosted::live) payload: Vec<u8>,
    pub(in crate::hosted::live) decoded: Option<crate::hosted::live::retained_json::JsonFrame>,
    /// Bootstrap RPCs must run now; their domain effect still owns this cursor.
    pub(in crate::hosted::live) prepared: Option<Option<ConversationUpdate>>,
    pub(in crate::hosted::live) sign_in: Option<crate::hosted::live::sign_in_retention::Admission>,
    pub(in crate::hosted::live) observation: Option<crate::RuntimeOutputUpdate>,
    // Last field: release only after the payload and queued node are gone.
    pub(in crate::hosted::live) _storage: Option<IngressReservation>,
}

impl HeldOutput {
    // formal: blocked — Preserve ownership of the retained JSON frame. | Serde JSON parser and borrowed frame | Borrow the original decoded frame when present. Otherwise decode the same retained bytes and return absent on malformed JSON. | hosted::live::acp::output::memory::tests::retained_identity_does_not_classify_json_rpc_errors_as_session_frames
    pub(in crate::hosted::live) fn frame(&self) -> Option<std::borrow::Cow<'_, serde_json::Value>> {
        match &self.decoded {
            Some(frame) => Some(std::borrow::Cow::Borrowed(frame)),
            None => serde_json::from_slice(&self.payload)
                .ok()
                .map(std::borrow::Cow::Owned),
        }
    }

    // formal: core — Project the JSON ID and report the proved refusal or empty receipt. | session_id_refusal, allows_empty_receipt
    pub(in crate::hosted::live) fn skip_foreign_metadata(
        &self,
        session: &str,
        boot_equal: Option<bool>,
    ) -> crate::Result<Option<&'static str>> {
        let Some(frame) = self.frame() else {
            return Ok(None);
        };
        let method = match frame.get("method").and_then(serde_json::Value::as_str) {
            Some("session/update") => "session/update",
            Some("session/request_permission") => "session/request_permission",
            _ => return Ok(None),
        };
        let session_value = frame.pointer("/params/sessionId");
        let id = match session_value {
            None => SessionIdCheck::Missing,
            Some(serde_json::Value::String(id)) => SessionIdCheck::String {
                matches_session: id == session,
            },
            Some(_) => SessionIdCheck::NonString,
        };
        if let Some(session_id_state) = session_id_refusal(id) {
            let actual = session_value
                .and_then(serde_json::Value::as_str)
                .filter(|id| super::super::super::acp_session_identity::validate(id).is_ok())
                .unwrap_or("");
            let kind = frame
                .pointer("/params/update/sessionUpdate")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            if retained_metadata_receipt::allows_empty_receipt(
                method,
                frame.get("id").is_some(),
                frame.get("result").is_some(),
                frame.get("error").is_some(),
                session,
                actual,
                kind,
            ) {
                return Ok(Some(diagnostic_update_kind(method, kind)));
            }
            let update_kind = diagnostic_update_kind(method, kind);
            // receive_output checked the frame stream before holding it. ACP
            // carries no verified earlier-session or child-session lineage.
            tracing::error!(
                method,
                session_id_state,
                update_kind,
                earlier_session_match = "unknown",
                child_session_match = "unknown",
                stream_equal = true,
                boot_equal = ?boot_equal,
                cursor = self.cursor,
                "retained output changed the original conversation identity"
            );
            return Err(AdapterError::Rejected(text(
                "retained output changed the original conversation identity",
            )));
        }
        Ok(None)
    }
}

// formal: blocked — Map only recognized ACP update categories to fixed diagnostic labels. | Serde message kinds and redacted log fields | Collapse arbitrary values to the fixed other label. Keep permission independent of the subtype. | hosted::live::acp::output::memory::tests::retained_identity_refusals_log_only_scoped_diagnostics
fn diagnostic_update_kind(method: &str, kind: &str) -> &'static str {
    match (method, kind) {
        ("session/request_permission", _) => "request_permission",
        (_, "session_info_update") => "session_info_update",
        (_, "usage_update") => "usage_update",
        (_, "agent_message_chunk") => "agent_message_chunk",
        (_, "agent_thought_chunk") => "agent_thought_chunk",
        (_, "user_message_chunk") => "user_message_chunk",
        (_, "tool_call") => "tool_call",
        (_, "tool_call_update") => "tool_call_update",
        (_, "plan") => "plan",
        (_, "available_commands_update") => "available_commands_update",
        (_, "current_mode_update") => "current_mode_update",
        (_, "config_option_update") => "config_option_update",
        (_, "") => "missing",
        _ => "other",
    }
}

const PROCESS_BYTES: usize = 16 * 1024 * 1024;
// A linked node has two pointers plus its value. Include conservative layout
// allowance; this is requested storage accounting, not allocator/RSS telemetry.
const NODE_BYTES: usize = size_of::<HeldOutput>() + 2 * size_of::<usize>() + 128;

// formal: blocked — Enable one shared process quota only when requested. | OnceLock, Arc and Tokio semaphore | Return no owner when disabled. All enabled attachments share the same 16 MiB budget. | hosted::live::acp::output::memory::tests::disabled_policy_uses_no_reservation_and_arithmetic_overflow_refuses
pub(super) fn process_budget(enabled: bool) -> Option<Arc<Semaphore>> {
    static BUDGET: OnceLock<Arc<Semaphore>> = OnceLock::new();
    enabled.then(|| {
        BUDGET
            .get_or_init(|| Arc::new(Semaphore::new(PROCESS_BYTES)))
            .clone()
    })
}

// formal: blocked — Charge the full payload and queue node before ownership transfers. | Tokio permit and shared ingress budget | A disabled budget returns no reservation. Overflow or insufficient capacity gives the same refusal without reserving partial storage. | hosted::live::acp::output::memory::tests::empty_payloads_still_charge_queue_nodes_and_drain_to_baseline
pub(super) fn reserve(
    budget: Option<&Arc<Semaphore>>,
    payload_bytes: usize,
    aggregate: Option<&IngressBudget>,
) -> crate::Result<Option<IngressReservation>> {
    let Some(budget) = budget else {
        return Ok(None);
    };
    let weight = payload_bytes.checked_add(NODE_BYTES).ok_or_else(capacity)?;
    IngressReservation::try_acquire(budget, aggregate, weight)
        .map(Some)
        .ok_or_else(capacity)
}

// formal: no decision — Construct the fixed retained-output quota diagnostic.
fn capacity() -> AdapterError {
    AdapterError::AtCapacity("retained raw output storage capacity exhausted".into())
}

pub(super) type OutputQueue = crate::acp_output_memory::OutputQueue<HeldOutput>;

#[cfg(test)]
#[path = "acp_output_memory_tests.rs"]
mod tests;
