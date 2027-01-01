//! Restricted retained-conversation recovery. No Layer 2 types or input payloads
//! cross this boundary. Only a native producer may supply the confirmation.
use cma_sandbox_contract::conversation_channel::ConversationChannel;
#[cfg(test)]
use cma_runtime_wire::{prompt_identity::PromptIdentity, runtime::RuntimeHandle};

pub use cma_runtime_wire::agent_capacity_recovery::{
    CapacityRecoveryConfirmation, CapacityRecoveryError, CapacityRecoveryNativeProof,
    CapacityRecoveryRequest, CapacityRecoveryResult, ConfirmedAgentState, RetainedAgentTarget,
    RetainedOutputBoundary,
};

/// An unpublished provider channel. Only the native recovery adapter can wrap it.
pub struct NativeRecoveryChannel(ConversationChannel);

impl cma_sandbox_contract::capacity_recovery::RecoveryChannel for NativeRecoveryChannel {
    type Channel = ConversationChannel;

    // formal: no decision — Borrow the exact original channel identifier.
    fn conversation_id(&self) -> Option<&str> {
        self.0.conversation_id.as_deref()
    }

    // formal: no decision — Unwrap the same unpublished channel.
    fn into_channel(self) -> Self::Channel {
        self.0
    }
}

pub type CapacityRecoveryConnection =
    cma_sandbox_contract::capacity_recovery::CapacityRecoveryConnection<NativeRecoveryChannel>;

// formal: core — Check the supplied receipt and the exact original unpublished channel. | cma_sandbox_contract::capacity_recovery::channel_identity_matches
pub(crate) fn verified_connection(
    request: &CapacityRecoveryRequest,
    channel: ConversationChannel,
    confirmation: CapacityRecoveryConfirmation,
) -> CapacityRecoveryResult<CapacityRecoveryConnection> {
    CapacityRecoveryConnection::verified(request, NativeRecoveryChannel(channel), confirmation)
}

#[cfg(test)]
pub(crate) mod tests;
