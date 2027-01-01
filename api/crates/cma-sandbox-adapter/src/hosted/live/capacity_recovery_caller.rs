use async_trait::async_trait;
use tokio::sync::mpsc;

use crate::agent_capacity_recovery::{
    CapacityRecoveryConfirmation, CapacityRecoveryConnection, CapacityRecoveryRequest,
    CapacityRecoveryResult,
};
use crate::{ConversationChannel, ConversationUpdate};

/// Implemented by a backend that can fence and inspect the retained native
/// process, attach it without input, and bind its output boundary atomically.
/// Unsupported retained runtimes must refuse; no state may be inferred from the
/// caller's expected active turn, a successful socket attach or an open receipt.
#[async_trait]
pub trait CapacityRecoveryNativeTransport: Send + Sync {
    async fn reattach_existing(
        &self,
        request: &CapacityRecoveryRequest,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> CapacityRecoveryResult<(ConversationChannel, CapacityRecoveryConfirmation)>;
}

// formal: blocked — Verify the original provider's channel and confirmation before exposing the connection. | Native async transport and private ConversationChannel | Delegate the complete admission and single invocation to Adapter and apply the original verified connection constructor to the native result. | hosted::capacity_recovery::tests::restricted_transport_validates_without_sending_input_or_retrying
pub(super) async fn reattach(
    transport: Option<&dyn CapacityRecoveryNativeTransport>,
    request: &CapacityRecoveryRequest,
    updates: mpsc::Sender<ConversationUpdate>,
) -> CapacityRecoveryResult<CapacityRecoveryConnection> {
    let (channel, confirmation) = cma_sandbox_adapter::hosted_capacity_recovery::reattach(
        transport,
        request,
        updates,
        |native, updates| native.reattach_existing(request, updates),
    )
    .await?;
    crate::agent_capacity_recovery::verified_connection(request, channel, confirmation)
}

#[cfg(test)]
use crate::agent_capacity_recovery::CapacityRecoveryError;

#[cfg(test)]
#[path = "capacity_recovery/tests.rs"]
mod tests;
