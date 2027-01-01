use serde::{Deserialize, Serialize};

use cma_types::operation_keys::DeterministicKeyTree;
use cma_types::AgentId;

use crate::agent_startup_ready::AgentStartupReady;

pub mod matching;
use matching::{open_receipt_matches, startup_receipt_admitted, ReceiptFacts, StartupFacts};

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
    // formal: no decision — Keep the three values in a receipt without a startup.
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
    // formal: core — Build the receipt of an admitted startup and keep it when it belongs to its own Agent and conversation. | original_open_receipt::matching::open_receipt_matches
    pub fn from_startup(
        operation_id: String,
        originating_fence: u64,
        proof: &AgentStartupReady,
        completed_at: String,
    ) -> Option<Self> {
        let receipt = Self::admitted(operation_id, originating_fence, proof, completed_at)?;
        receipt
            .matches(&proof.agent_id, &proof.conversation_id)
            .then_some(receipt)
    }

    // formal: core — Pass both fences and the generation, then copy the startup into its receipt. | original_open_receipt::matching::startup_receipt_admitted
    fn admitted(
        operation_id: String,
        originating_fence: u64,
        proof: &AgentStartupReady,
        completed_at: String,
    ) -> Option<Self> {
        startup_receipt_admitted(
            proof.authority_fence,
            originating_fence,
            proof.runtime_generation,
        )
        .then(|| Self {
            step: OriginalOpenKind::Open,
            operation_id: proof.effect_key.clone(),
            request_sha256: proof.open_request_sha256.clone(),
            completed_at,
            startup: Some(OriginalStartup {
                operation_id,
                originating_fence,
                conversation_id: proof.conversation_id.clone(),
            }),
        })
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

    // formal: core — Pass the stored receipt with its read time and the key that its startup gives. | original_open_receipt::matching::open_receipt_matches
    pub fn matches(&self, agent_id: &AgentId, conversation_id: &str) -> bool {
        let key = self.startup.as_ref().map(|startup| {
            DeterministicKeyTree::new(
                agent_id.as_str(),
                &startup.operation_id,
                startup.originating_fence,
            )
            .supervisor_operation_key("open_agent_complete")
        });
        let startup = self.startup.as_ref().zip(key.as_ref());
        open_receipt_matches(
            ReceiptFacts {
                operation_id: &self.operation_id,
                request_sha256: &self.request_sha256,
                completed_at: cma_types::seconds_from_rfc3339(&self.completed_at),
                startup: startup.map(|(startup, key)| StartupFacts {
                    operation_id: &startup.operation_id,
                    originating_fence: startup.originating_fence,
                    conversation_id: &startup.conversation_id,
                    derived_key: key.as_str(),
                }),
            },
            agent_id.as_str(),
            conversation_id,
        )
    }
}
