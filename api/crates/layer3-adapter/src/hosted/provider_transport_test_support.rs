//! Test-support hooks for observing and seeding provider attachment-receipt caches.
use super::*;
use crate::hosted::HostedAttachmentIdentity;

impl ProviderHostedControlTransport {
    pub async fn cached_attachment_receipt(
        &self,
        handle: &RuntimeHandle,
        slot: &AgentSlot,
    ) -> Option<HostedAttachmentIdentity> {
        self.state
            .lock()
            .await
            .attachment_receipts
            .get(&(handle.clone(), slot.clone()))
            .map(|entry| entry.identity.clone())
    }

    pub async fn remove_attachment_receipt(
        &self,
        handle: &RuntimeHandle,
        slot: &AgentSlot,
    ) -> Option<HostedAttachmentIdentity> {
        self.state
            .lock()
            .await
            .attachment_receipts
            .remove(&(handle.clone(), slot.clone()))
            .map(|entry| entry.identity)
    }

    pub async fn insert_attachment_receipt(
        &self,
        handle: &RuntimeHandle,
        slot: &AgentSlot,
        identity: HostedAttachmentIdentity,
    ) {
        self.state.lock().await.attachment_receipts.insert(
            (handle.clone(), slot.clone()),
            AttachmentReceipt {
                domain: AttachmentDomain::Agent,
                identity,
                stream: Arc::new(std::sync::OnceLock::new()),
            },
        );
    }

    pub fn attachment_identity_lookup_count(
        &self,
        handle: &RuntimeHandle,
        slot: &AgentSlot,
    ) -> usize {
        self.attachment_identity_lookups
            .lock()
            .unwrap()
            .get(&(handle.clone(), slot.clone()))
            .copied()
            .unwrap_or(0)
    }
}
