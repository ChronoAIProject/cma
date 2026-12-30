//! Restricted retained-conversation recovery. No Layer 2 types or input payloads
//! cross this boundary. Only a native producer may supply the confirmation.
use crate::ConversationChannel;
#[cfg(test)]
use crate::{PromptIdentity, RuntimeHandle};

pub use cma_runtime_wire::agent_capacity_recovery::{
    CapacityRecoveryConfirmation, CapacityRecoveryError, CapacityRecoveryNativeProof,
    CapacityRecoveryRequest, CapacityRecoveryResult, ConfirmedAgentState, RetainedAgentTarget,
    RetainedOutputBoundary,
};

/// Constructed only after the producer's identity/state/output proof validates.
/// The CMA recovery adapter keeps this channel unpublished until durable commit.
pub struct CapacityRecoveryConnection {
    channel: ConversationChannel,
    confirmation: CapacityRecoveryConfirmation,
}

impl CapacityRecoveryConnection {
    pub(crate) fn verified(
        request: &CapacityRecoveryRequest,
        channel: ConversationChannel,
        confirmation: CapacityRecoveryConfirmation,
    ) -> CapacityRecoveryResult<Self> {
        confirmation.validate_for(request)?;
        if channel.conversation_id.as_deref() != Some(request.target.conversation_id.as_str()) {
            return Err(CapacityRecoveryError::IdentityConflict);
        }
        Ok(Self {
            channel,
            confirmation,
        })
    }

    pub fn confirmation(&self) -> &CapacityRecoveryConfirmation {
        &self.confirmation
    }

    /// Only the durable recovery consumer may pass this into staged registry
    /// activation. This operation itself sends no input or acknowledgement.
    pub fn into_parts(self) -> (ConversationChannel, CapacityRecoveryConfirmation) {
        (self.channel, self.confirmation)
    }
}

#[cfg(test)]
pub(crate) mod tests;
