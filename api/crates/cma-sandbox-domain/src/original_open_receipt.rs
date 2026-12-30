use serde::{Deserialize, Serialize};

use cma_types::operation_keys::DeterministicKeyTree;
use cma_types::AgentId;

use crate::agent_startup_ready::AgentStartupReady;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("original_open_receipt_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OriginalOpenReceipt {
    step: OriginalOpenKind,
    pub operation_id: String,
    pub request_sha256: String,
    pub completed_at: String,
    startup: Option<OriginalStartup>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct OriginalStartup {
    operation_id: String,
    originating_fence: u64,
    conversation_id: String,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "OriginalStartup", rename = "OriginalStartup")]
#[serde(deny_unknown_fields)]
struct OriginalStartupWire {
    operation_id: String,
    originating_fence: u64,
    conversation_id: String,
}

impl Serialize for OriginalStartup {
    // formal: no decision — Forward the stored representation through Serde.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        OriginalStartupWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for OriginalStartup {
    // formal: no decision — Read the stored representation through Serde.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        OriginalStartupWire::deserialize(deserializer)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OriginalOpenKind {
    Open,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "OriginalOpenKind", rename = "OriginalOpenKind")]
enum OriginalOpenKindWire {
    #[serde(rename = "open_conversation")]
    Open,
}

impl Serialize for OriginalOpenKind {
    // formal: no decision — Forward the stored representation through Serde.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        OriginalOpenKindWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for OriginalOpenKind {
    // formal: no decision — Read the stored representation through Serde.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        OriginalOpenKindWire::deserialize(deserializer)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(
    remote = "OriginalOpenReceipt",
    rename = "OriginalOpenReceipt",
    deny_unknown_fields
)]
struct OriginalOpenReceiptWire {
    step: OriginalOpenKind,
    operation_id: String,
    request_sha256: String,
    completed_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    startup: Option<OriginalStartup>,
}

impl Serialize for OriginalOpenReceipt {
    // formal: no decision — Retain the existing Serde receipt representation.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        OriginalOpenReceiptWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for OriginalOpenReceipt {
    // formal: no decision — Read the existing Serde receipt representation.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        OriginalOpenReceiptWire::deserialize(deserializer)
    }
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
    #[cfg_attr(verus_keep_ghost, verus_spec(observed => ensures original_open_startup_rule(self, observed)))]
    pub fn startup_evidence(&self) -> Option<(&str, u64, &str)> {
        match &self.startup {
            Some(startup) => Some((
                startup.operation_id.as_str(),
                startup.originating_fence,
                startup.conversation_id.as_str(),
            )),
            None => None,
        }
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
