//! Retained parent-bound input provenance.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("interaction_continuation_spec.rs");

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use cma_types::ids::{AgentCommandId, AgentResponseId};

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ExternalEventContinuation<Proof = serde_json::Value> {
    pub parent_command_id: AgentCommandId,
    pub parent_response_id: AgentResponseId,
    pub parent_fingerprint: String,
    /// Actual authorization revision of the original Manager command.
    pub binding_generation: u64,
    /// Separately verified optional generation of the external source request.
    pub source_generation: Option<u64>,
    pub source_expires_at: i64,
    /// Stable source-defined artifact slot; changed content cannot mint a slot.
    pub artifact_id: String,
    pub source_proof: Proof,
}

impl ExternalEventContinuation {
    // formal: core — Derive the retained continuation key from its original parent command ID and artifact slot. | serde_json and SHA-256 | Serialize the checked tuple and render the original digest prefix. | sandbox::agent_io::interaction_continuation::continuation_key_input
    pub fn key(&self) -> String {
        format!(
            "external-supplement-v1:{:x}",
            Sha256::digest(
                serde_json::to_vec(&continuation_key_input(self)).expect("typed identity")
            )
        )
    }
}

// Rule — The continuation key tuple borrows the original parent command ID and artifact slot in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures continuation_key_rule(provenance, result)))]
pub fn continuation_key_input<Proof>(
    provenance: &ExternalEventContinuation<Proof>,
) -> (&str, &str) {
    (
        provenance.parent_command_id.as_str(),
        provenance.artifact_id.as_str(),
    )
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl<Proof: serde::Serialize> serde::Serialize for ExternalEventContinuation<Proof> { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de, Proof: serde::Deserialize<'de>> serde::Deserialize<'de> for ExternalEventContinuation<Proof> { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
