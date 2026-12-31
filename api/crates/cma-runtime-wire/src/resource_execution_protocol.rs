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
    // Rule — Map the six operation tags to their exact three protocol capabilities.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == execution_operation_capability_rule(self)))]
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
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ReceiverChallengeV1 {
    pub protocol: u32,
    pub receiver: ReceiverKey,
    pub nonce: OpaqueId,
    pub created_tick_ms: u64,
    pub deadline_tick_ms: u64,
}

impl ReceiverChallengeV1 {
    // Rule — Refuse a wrong version before requiring an inclusive 1–3000ms lease span.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == receiver_challenge_admission(self)))]
    pub fn validate(&self) -> ProtocolResult<()> {
        lease_result::checked_lease_result(self, None)
    }

    // Rule — Refuse version and span errors before the wrong audience and the half-open clock window.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == receiver_challenge_clock_rule(self, receiver, tick_ms)))]
    pub fn check_at(&self, receiver: &ReceiverKey, tick_ms: u64) -> ProtocolResult<()> {
        lease_result::checked_lease_result(
            self,
            Some((self.receiver.same_receiver(receiver), tick_ms)),
        )
    }
}

mod lease_result {
    use super::*;

    // Rule — Use the exact version outcome and translate each checked lease result to its protocol refusal.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == receiver_challenge_result_rule(challenge, directed)))]
    pub fn checked_lease_result(
        challenge: &ReceiverChallengeV1,
        directed: Option<(bool, u64)>,
    ) -> ProtocolResult<()> {
        match lease::lease_status(
            version(challenge.protocol).is_ok(),
            challenge.created_tick_ms,
            challenge.deadline_tick_ms,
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
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ExecutionOperation { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ExecutionOperation { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ReceiverChallengeV1 { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ReceiverChallengeV1 { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
