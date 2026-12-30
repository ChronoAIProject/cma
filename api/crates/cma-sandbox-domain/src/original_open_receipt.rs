use serde::{Deserialize, Serialize};

use cma_types::operation_keys::DeterministicKeyTree;
use cma_types::AgentId;

use crate::agent_startup_ready::AgentStartupReady;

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
    // formal: open — Prove the exact admitted-fence guard and retained startup receipt projection.
    pub fn from_startup(
        operation_id: String,
        originating_fence: u64,
        proof: &AgentStartupReady,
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

    /// Borrow the exact stored startup operation ID, original fence and conversation ID.
    // formal: open — Prove this view preserves the three startup values whenever the receipt has startup evidence.
    pub fn startup_evidence(&self) -> Option<(&str, u64, &str)> {
        self.startup.as_ref().map(|startup| {
            (
                startup.operation_id.as_str(),
                startup.originating_fence,
                startup.conversation_id.as_str(),
            )
        })
    }

    // formal: open — Prove exact retained record and key binding after timestamp parsing and deterministic key formatting.
    pub fn matches(&self, agent_id: &AgentId, conversation_id: &str) -> bool {
        if self.request_sha256.len() != 64
            || !self
                .request_sha256
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            || cma_types::seconds_from_rfc3339(&self.completed_at).is_none()
        {
            return false;
        }
        match &self.startup {
            Some(startup) => {
                startup.originating_fence > 0
                    && !startup.operation_id.trim().is_empty()
                    && !startup.conversation_id.trim().is_empty()
                    && startup.conversation_id == conversation_id
                    && DeterministicKeyTree::new(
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
