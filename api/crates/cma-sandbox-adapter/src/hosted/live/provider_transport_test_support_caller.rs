//! Layer 3 test ports for the provider attachment-receipt cache.

use cma_sandbox_adapter::provider_transport_test_support as cache;

use super::{AgentSlot, ProviderHostedControlTransport, RuntimeHandle};
use crate::hosted::HostedAttachmentIdentity;

impl ProviderHostedControlTransport {
    pub async fn cached_attachment_receipt(
        &self,
        handle: &RuntimeHandle,
        slot: &AgentSlot,
    ) -> Option<HostedAttachmentIdentity> {
        cache::cached_attachment_receipt(
            &self.state,
            |state| &state.attachment_receipts,
            handle,
            slot,
        )
        .await
    }

    pub async fn remove_attachment_receipt(
        &self,
        handle: &RuntimeHandle,
        slot: &AgentSlot,
    ) -> Option<HostedAttachmentIdentity> {
        cache::remove_attachment_receipt(
            &self.state,
            |state| &mut state.attachment_receipts,
            handle,
            slot,
        )
        .await
    }

    pub async fn insert_attachment_receipt(
        &self,
        handle: &RuntimeHandle,
        slot: &AgentSlot,
        identity: HostedAttachmentIdentity,
    ) {
        cache::insert_attachment_receipt(
            &self.state,
            |state| &mut state.attachment_receipts,
            handle,
            slot,
            identity,
        )
        .await;
    }

    pub fn attachment_identity_lookup_count(
        &self,
        handle: &RuntimeHandle,
        slot: &AgentSlot,
    ) -> usize {
        cache::attachment_identity_lookup_count(&self.attachment_identity_lookups, handle, slot)
    }
}
