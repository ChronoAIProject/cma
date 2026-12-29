pub mod receipts;
pub use receipts::*;
pub mod identity;
#[cfg(test)]
#[path = "resource_execution_protocol_sender_tests.rs"]
mod sender_tests;
pub use cma_resource_execution_protocol::{
    decode_message, sender, version, ProtocolError, ProtocolResult, MAX_MESSAGE_BYTES,
    PROTOCOL_VERSION,
};
pub use identity::*;
use serde::{Deserialize, Serialize};
pub const CONTROL_ROUTE_PREFIX: &str = "/runtime/resource-execution/v1";
pub const MAX_LEASE_MS: u64 = 3_000;
pub const RENEW_AFTER_MS: u64 = 1_000;
pub const STOP_BOUND_MS: u64 = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionOperation {
    Prompt,
    RecoverablePrompt,
    Steer,
    PermissionAnswer,
    Configure,
    ContextChange,
}

impl ExecutionOperation {
    pub fn capability(self) -> ProtectedCapability {
        match self {
            Self::Prompt | Self::RecoverablePrompt | Self::Steer => ProtectedCapability::Prompt,
            Self::PermissionAnswer => ProtectedCapability::ResolveApproval,
            Self::Configure | Self::ContextChange => ProtectedCapability::OperateAgent,
        }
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
    pub fn validate(&self) -> ProtocolResult<()> {
        version(self.protocol)?;
        if !self
            .deadline_tick_ms
            .checked_sub(self.created_tick_ms)
            .is_some_and(|duration| duration > 0 && duration <= MAX_LEASE_MS)
        {
            return Err(ProtocolError::InvalidIdentity);
        }
        Ok(())
    }

    pub fn check_at(&self, receiver: &ReceiverKey, tick_ms: u64) -> ProtocolResult<()> {
        self.validate()?;
        if &self.receiver != receiver {
            return Err(ProtocolError::AudienceMismatch);
        }
        if tick_ms < self.created_tick_ms || tick_ms >= self.deadline_tick_ms {
            return Err(ProtocolError::Expired);
        }
        Ok(())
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
