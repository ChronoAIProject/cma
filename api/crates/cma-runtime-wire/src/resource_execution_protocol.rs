mod input_checks;
mod lease;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("resource_execution_lease_exports_spec.rs");

pub mod receipts;
pub use receipts::*;
pub mod identity;
#[cfg(test)]
#[path = "resource_execution_sender_tests.rs"]
mod sender_tests;
pub use cma_resource_execution_protocol::{
    decode_message, sender, version, ProtocolError, ProtocolResult, MAX_MESSAGE_BYTES,
    PROTOCOL_VERSION,
};
pub use identity::*;
use serde::{Deserialize, Serialize};
pub const CONTROL_ROUTE_PREFIX: &str = "/runtime/resource-execution/v1";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_LEASE_MS: u64 = 3_000;
pub const RENEW_AFTER_MS: u64 = 1_000;
pub const STOP_BOUND_MS: u64 = 10_000;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum ExecutionOperation {
    Prompt,
    RecoverablePrompt,
    Steer,
    PermissionAnswer,
    Configure,
    ContextChange,
}

impl ExecutionOperation {
    // formal: core — Map each command kind to its exact Prompt, ResolveApproval or OperateAgent capability. | resource_execution_protocol::input_checks::execution_capability
    pub fn capability(self) -> ProtectedCapability {
        input_checks::execution_capability(
            self,
            ProtectedCapability::Prompt,
            ProtectedCapability::ResolveApproval,
            ProtectedCapability::OperateAgent,
        )
    }
}
/// Both clock values belong to this receiver boot's suspend-aware clock.
/// Delivery time must never be used to recompute the original deadline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiverChallengeV1 {
    pub protocol: u32,
    pub receiver: ReceiverKey,
    pub nonce: OpaqueId,
    pub created_tick_ms: u64,
    pub deadline_tick_ms: u64,
}

impl ReceiverChallengeV1 {
    // formal: core — Validate the version before the positive, at-most-3000ms lease span. | resource_execution_protocol::lease::lease_status
    pub fn validate(&self) -> ProtocolResult<()> {
        self.lease_result(None)
    }

    // formal: core — Refuse invalid lease evidence, then the wrong receiver, then ticks outside the half-open interval. | resource_execution_protocol::lease::lease_status
    pub fn check_at(&self, receiver: &ReceiverKey, tick_ms: u64) -> ProtocolResult<()> {
        self.lease_result(Some((&self.receiver == receiver, tick_ms)))
    }

    // formal: core — Supply the version result and exact ticks, then map the outcome to its protocol result. | resource_execution_protocol::lease::lease_status
    fn lease_result(&self, directed: Option<(bool, u64)>) -> ProtocolResult<()> {
        match lease::lease_status(
            version(self.protocol).is_ok(),
            self.created_tick_ms,
            self.deadline_tick_ms,
            directed,
        ) {
            lease::LeaseStatus::Unsupported => Err(ProtocolError::Unsupported),
            lease::LeaseStatus::InvalidIdentity => Err(ProtocolError::InvalidIdentity),
            lease::LeaseStatus::AudienceMismatch => Err(ProtocolError::AudienceMismatch),
            lease::LeaseStatus::Expired => Err(ProtocolError::Expired),
            lease::LeaseStatus::Accepted => Ok(()),
        }
    }
}
/// A capability is advertised by an implementation only after native start,
/// containment and egress qualification. A DTO alone proves none of these.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExecutionCapabilities {
    pub protocol: u32,
    pub targeted_native_stop: bool,
    pub mediated_effects: bool,
    pub mixed_principal_control: bool,
}
