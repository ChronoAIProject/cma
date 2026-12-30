//! Retained evidence records for an unpublished runtime recovery.

use serde::{Deserialize, Serialize};

use super::{lifecycle::ActiveOpLease, SandboxRotationIdentity};
use crate::{AgentId, SandboxId};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxRecoveryConversationProof {
    pub agent_id: AgentId,
    pub conversation_id: String,
    /// Digest of the exact original conversation history observed by the provider.
    pub history_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxUnpublishedRecoveryProof {
    pub sandbox_id: SandboxId,
    pub runtime_id: String,
    pub runtime_generation: u64,
    /// Exact uncompleted allocation whose provider authority was independently
    /// proved. The retained source generation and binding remain unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reserved_provision: Option<super::SandboxRuntimeProvisionReservation>,
    /// Current allocation independently verified against the exact retained home
    /// and rendered request when older code lost its original operation record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_provision_generation: Option<u64>,
    pub home_identity: String,
    pub boot_id: Option<String>,
    /// Fresh provider evidence proves the old runtime cannot execute. This is
    /// required for the empty-Agent case with unfinished Workspace preparation.
    pub runtime_process_absent: bool,
    /// Always true: a separate durable receipt is required before suspension.
    pub requires_native_quiescence: bool,
    /// Opaque provider process/source inspection, never interpreted by core.
    pub provider_plan: serde_json::Value,
    pub provider_plan_sha256: String,
    pub conversations: Vec<SandboxRecoveryConversationProof>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxUnpublishedRecoveryState {
    pub operation_id: String,
    pub admitted_at: String,
    pub identity: SandboxRotationIdentity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reserved_predecessor: Option<ActiveOpLease>,
    pub proof: Box<SandboxUnpublishedRecoveryProof>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiescence: Option<SandboxUnpublishedRecoveryQuiescence>,
}

/// Trusted adapter evidence after graceful completion. The provider verifies
/// original history prefixes and files, final persisted histories and process
/// absence, and journals its receipt on the original home for crash replay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxUnpublishedRecoveryQuiescence {
    pub operation_id: String,
    pub runtime_id: String,
    pub runtime_generation: u64,
    pub home_identity: String,
    pub boot_id: Option<String>,
    pub provider_plan_sha256: String,
    pub runtime_process_absent: bool,
    pub conversations: Vec<SandboxRecoveryConversationProof>,
    pub completed_at: String,
}
