//! Retained parent-bound input provenance.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use cma_types::ids::{AgentCommandId, AgentResponseId};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExternalEventContinuation {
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
    pub source_proof: serde_json::Value,
}
impl ExternalEventContinuation {
    pub fn key(&self) -> String {
        format!(
            "external-supplement-v1:{:x}",
            Sha256::digest(
                serde_json::to_vec(&(&self.parent_command_id, &self.artifact_id))
                    .expect("typed identity")
            )
        )
    }
}
