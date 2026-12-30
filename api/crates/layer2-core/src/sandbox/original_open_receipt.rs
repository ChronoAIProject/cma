use serde::{Deserialize, Serialize};

use crate::ids::AgentId;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OriginalOpenReceipt {
    step: OriginalOpenKind,
    pub operation_id: String,
    pub request_sha256: String,
    pub completed_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    startup: Option<OriginalStartup>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct OriginalStartup {
    operation_id: String,
    originating_fence: u64,
    conversation_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum OriginalOpenKind {
    #[serde(rename = "open_conversation")]
    Open,
}

impl OriginalOpenReceipt {
    /// Keep the persisted receipt layout used for recovery admission fingerprints.
    pub fn new(operation_id: String, request_sha256: String, completed_at: String) -> Self {
        Self {
            step: OriginalOpenKind::Open,
            operation_id,
            request_sha256,
            completed_at,
            startup: None,
        }
    }

    /// Bind the original publication to its admitted operation and retained conversation.
    pub fn from_startup(
        operation_id: String,
        originating_fence: u64,
        proof: &crate::sandbox::store::AgentStartupReady,
        completed_at: String,
    ) -> Option<Self> {
        if proof.authority_fence < originating_fence || proof.runtime_generation == 0 {
            return None;
        }
        let receipt = Self {
            step: OriginalOpenKind::Open,
            operation_id: proof.effect_key.clone(),
            request_sha256: proof.open_request_sha256.clone(),
            completed_at,
            startup: Some(OriginalStartup {
                operation_id,
                originating_fence,
                conversation_id: proof.conversation_id.clone(),
            }),
        };
        receipt
            .matches(&proof.agent_id, &proof.conversation_id)
            .then_some(receipt)
    }

    pub(in crate::sandbox) fn matches(&self, agent_id: &AgentId, conversation_id: &str) -> bool {
        if self.request_sha256.len() != 64
            || !self
                .request_sha256
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            || crate::seconds_from_rfc3339(&self.completed_at).is_none()
        {
            return false;
        }
        match &self.startup {
            Some(startup) => {
                startup.originating_fence > 0
                    && !startup.operation_id.trim().is_empty()
                    && !startup.conversation_id.trim().is_empty()
                    && startup.conversation_id == conversation_id
                    && crate::operation_keys::DeterministicKeyTree::new(
                        agent_id.as_str(),
                        &startup.operation_id,
                        startup.originating_fence,
                    )
                    .supervisor_operation_key("open_agent_complete")
                    .as_str()
                        == self.operation_id
            }
            None => self.operation_id == format!("agent:{agent_id}:open:v1"),
        }
    }
}
