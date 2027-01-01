//! Conversation identity observed by the provider recovery port.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("capacity_recovery_spec.rs");

// Rule — Bind the recovered Channel to the exact conversation in the request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == recovery_channel_id(observed, expected)))]
pub fn channel_identity_matches(observed: Option<&str>, expected: &str) -> bool {
    match observed {
        Some(id) => id == expected,
        None => false,
    }
}

use cma_runtime_wire::agent_capacity_recovery::{
    CapacityRecoveryConfirmation, CapacityRecoveryError, CapacityRecoveryRequest,
    CapacityRecoveryResult,
};

/// A provider owns construction of its unpublished channel. Only the bound conversation
/// identifier can be observed before the provider consumes this wrapper.
pub trait RecoveryChannel {
    type Channel;
    fn conversation_id(&self) -> Option<&str>;
    fn into_channel(self) -> Self::Channel;
}

/// Keep the confirmed incarnation and its unpublished channel under the same owner.
pub struct CapacityRecoveryConnection<Port> {
    channel: Port,
    confirmation: CapacityRecoveryConfirmation,
}

impl<Port: RecoveryChannel> CapacityRecoveryConnection<Port> {
    // formal: core — Check the retained Wire receipt, then compare the actual unpublished channel identity. | Wire receipt and typed provider channel | Preserve the first validation error and the same verified channel. | channel_identity_matches
    pub fn verified(
        request: &CapacityRecoveryRequest,
        channel: Port,
        confirmation: CapacityRecoveryConfirmation,
    ) -> CapacityRecoveryResult<Self> {
        confirmation.validate_for(request)?;
        if !channel_identity_matches(
            channel.conversation_id(),
            request.target.conversation_id.as_str(),
        ) {
            return Err(CapacityRecoveryError::IdentityConflict);
        }
        Ok(Self {
            channel,
            confirmation,
        })
    }

    // formal: no decision — Borrow the original retained confirmation.
    pub fn confirmation(&self) -> &CapacityRecoveryConfirmation {
        &self.confirmation
    }

    /// Only the durable recovery consumer may pass this into staged registry
    /// activation. This operation itself sends no input or acknowledgement.
    // formal: no decision — Return the original channel and confirmation.
    pub fn into_parts(self) -> (Port::Channel, CapacityRecoveryConfirmation) {
        (self.channel.into_channel(), self.confirmation)
    }
}
