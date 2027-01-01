#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use serde::{Deserialize, Serialize};

use crate::{valid_home_identity, AdapterError, AgentSlot, ConversationId, Result};

#[cfg(verus_keep_ghost)]
verus! {
    // The ACP schema owns this session ID. Frame dispatch uses only its containing request tag.
    #[verifier::external_type_specification]
    pub struct AcpSessionIdModel(ConversationId);
}

/// Read-only prepared-slot health query scoped to the current preparation lease.
///
/// Unlike WebSocket attachment, this check requires neither process-local
/// `attachment_receipts` nor Agent transport ownership and runs identically on
/// any replica holding the preparation lease.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct PreparedAgentStatusRequest {
    pub sandbox_id: String,
    pub generation: u64,
    pub home_identity: String,
    pub boot_id: String,
    pub workspace_id: String,
    pub slot: AgentSlot,
    pub open_rt_op_id: String,
    pub conversation_id: ConversationId,
    pub authority_fence: u64,
}

impl PreparedAgentStatusRequest {
    pub fn validate(&self) -> Result<()> {
        if !valid_identity(&self.sandbox_id)
            || self.generation == 0
            || !valid_home_identity(&self.home_identity)
            || !valid_lower_hex(&self.boot_id, 32)
            || !valid_identity(&self.workspace_id)
            || !valid_slot(self.slot.as_str())
            || !valid_lower_hex(&self.open_rt_op_id, 64)
            || !valid_conversation(&self.conversation_id)
            || self.authority_fence == 0
        {
            return Err(AdapterError::Rejected(
                "prepared agent status request identity is invalid".into(),
            ));
        }
        Ok(())
    }
}

/// Echoed runtime proof that one unowned prepared Agent slot is still live on
/// the exact recorded boot, accepted Open operation, and conversation under a
/// non-stale preparation lease.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreparedAgentStatus {
    pub sandbox_id: String,
    pub generation: u64,
    pub home_identity: String,
    pub boot_id: String,
    pub workspace_id: String,
    pub slot: AgentSlot,
    pub open_rt_op_id: String,
    pub conversation_id: ConversationId,
    pub authority_fence: u64,
}

impl PreparedAgentStatus {
    pub fn validate_for(&self, request: &PreparedAgentStatusRequest) -> Result<()> {
        request.validate()?;
        if self.sandbox_id != request.sandbox_id
            || self.generation != request.generation
            || self.home_identity != request.home_identity
            || self.boot_id != request.boot_id
            || self.workspace_id != request.workspace_id
            || self.slot != request.slot
            || self.open_rt_op_id != request.open_rt_op_id
            || self.conversation_id != request.conversation_id
            || self.authority_fence != request.authority_fence
        {
            return Err(AdapterError::Rejected(
                "prepared agent status does not match this prepared runtime".into(),
            ));
        }
        Ok(())
    }
}

fn valid_identity(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && value.trim() == value
        && !value.chars().any(char::is_control)
}

fn valid_slot(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value != "."
        && value != ".."
        && !value.starts_with('.')
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

fn valid_lower_hex(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn valid_conversation(conversation: &ConversationId) -> bool {
    let value: &str = conversation.0.as_ref();
    !value.is_empty()
        && value.len() <= 512
        && value.trim() == value
        && !value.chars().any(char::is_control)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::{RequestFrame, ResponseFrame};

    fn sample_request() -> PreparedAgentStatusRequest {
        PreparedAgentStatusRequest {
            sandbox_id: "sbx_prepared_1".into(),
            generation: 1,
            home_identity: "A".repeat(43),
            boot_id: "a".repeat(32),
            workspace_id: "ws_prepared_1".into(),
            slot: AgentSlot::new("agt_prepared_1"),
            open_rt_op_id: "b".repeat(64),
            conversation_id: ConversationId::new("conv-prepared-1"),
            authority_fence: 5,
        }
    }

    fn sample_status(request: &PreparedAgentStatusRequest) -> PreparedAgentStatus {
        PreparedAgentStatus {
            sandbox_id: request.sandbox_id.clone(),
            generation: request.generation,
            home_identity: request.home_identity.clone(),
            boot_id: request.boot_id.clone(),
            workspace_id: request.workspace_id.clone(),
            slot: request.slot.clone(),
            open_rt_op_id: request.open_rt_op_id.clone(),
            conversation_id: request.conversation_id.clone(),
            authority_fence: request.authority_fence,
        }
    }

    #[test]
    fn prepared_agent_status_wire_roundtrip_and_strict_fields() {
        let request = sample_request();
        let status = sample_status(&request);
        status.validate_for(&request).unwrap();

        let req_json = serde_json::to_value(RequestFrame::PreparedAgentStatus(request.clone()))
            .expect("request serializes");
        assert_eq!(req_json["t"], "prepared_agent_status");
        assert_eq!(
            serde_json::from_value::<RequestFrame>(req_json.clone()).unwrap(),
            RequestFrame::PreparedAgentStatus(request.clone())
        );
        let mut extra_req = req_json;
        extra_req["unexpected"] = serde_json::json!(true);
        assert!(serde_json::from_value::<RequestFrame>(extra_req).is_err());

        let resp_json = serde_json::to_value(ResponseFrame::PreparedAgentStatus(status.clone()))
            .expect("response serializes");
        assert_eq!(resp_json["t"], "prepared_agent_status");
        assert_eq!(
            serde_json::from_value::<ResponseFrame>(resp_json.clone()).unwrap(),
            ResponseFrame::PreparedAgentStatus(status)
        );
        let mut extra_resp = resp_json;
        extra_resp["unexpected"] = serde_json::json!(true);
        assert!(serde_json::from_value::<ResponseFrame>(extra_resp).is_err());
    }

    #[test]
    fn prepared_agent_status_rejects_invalid_requests_and_mismatched_replies() {
        let valid = sample_request();
        for invalid in [
            PreparedAgentStatusRequest {
                sandbox_id: String::new(),
                ..valid.clone()
            },
            PreparedAgentStatusRequest {
                generation: 0,
                ..valid.clone()
            },
            PreparedAgentStatusRequest {
                home_identity: "short".into(),
                ..valid.clone()
            },
            PreparedAgentStatusRequest {
                boot_id: "A".repeat(32),
                ..valid.clone()
            },
            PreparedAgentStatusRequest {
                workspace_id: " bad\n".into(),
                ..valid.clone()
            },
            PreparedAgentStatusRequest {
                slot: AgentSlot::new("../escape"),
                ..valid.clone()
            },
            PreparedAgentStatusRequest {
                open_rt_op_id: "b".repeat(63),
                ..valid.clone()
            },
            PreparedAgentStatusRequest {
                conversation_id: ConversationId::new(""),
                ..valid.clone()
            },
            PreparedAgentStatusRequest {
                authority_fence: 0,
                ..valid.clone()
            },
        ] {
            assert!(matches!(invalid.validate(), Err(AdapterError::Rejected(_))));
        }

        let base = sample_status(&valid);
        for wrong in [
            PreparedAgentStatus {
                sandbox_id: "sbx_other".into(),
                ..base.clone()
            },
            PreparedAgentStatus {
                generation: 2,
                ..base.clone()
            },
            PreparedAgentStatus {
                home_identity: "B".repeat(43),
                ..base.clone()
            },
            PreparedAgentStatus {
                boot_id: "c".repeat(32),
                ..base.clone()
            },
            PreparedAgentStatus {
                workspace_id: "ws_other".into(),
                ..base.clone()
            },
            PreparedAgentStatus {
                slot: AgentSlot::new("agt_other"),
                ..base.clone()
            },
            PreparedAgentStatus {
                open_rt_op_id: "d".repeat(64),
                ..base.clone()
            },
            PreparedAgentStatus {
                conversation_id: ConversationId::new("conv-other"),
                ..base.clone()
            },
            PreparedAgentStatus {
                authority_fence: 6,
                ..base.clone()
            },
        ] {
            assert!(matches!(
                wrong.validate_for(&valid),
                Err(AdapterError::Rejected(_))
            ));
        }
    }
}
