//! Keep the original Bridge tasks and lock around the lower attachment publication.
use super::*;
use cma_sandbox_adapter::hosted_link_registration::publish_verified;
pub(super) use cma_sandbox_adapter::hosted_link_registration::VerifiedAttachment;
use cma_sandbox_adapter::hosted_link_registration_policy::{
    link_registration_cleanup_matches, link_registration_route, next_link_id, RegistrationRoute,
};

impl TransportState {
    // formal: blocked — Publish into the original locked receipt and order maps. | Rust BTreeMap and Adapter attachment publication | Pass the actual key, exact maps and verified receipt to publish_verified. | hosted::provider_transport::link_registration::tests::cancelling_replacement_cannot_orphan_either_registered_socket
    fn publish_verified(
        &mut self,
        key: &(RuntimeHandle, AgentSlot),
        verified: VerifiedAttachment,
    ) -> Result<Option<AttachmentDomain>, ()> {
        publish_verified(
            key,
            &mut self.attachment_order,
            &mut self.attachment_receipts,
            verified,
        )
    }
}

impl ProviderHostedControlTransport {
    // formal: blocked — Register the exact admitted link and give its reader ownership of cleanup. | Tokio lock, tasks and cancellation | Apply the checked epoch route, allocate the original next nonzero link ID, then clean up only the completed registered ID. | hosted::provider_transport::link_registration::tests::a_stalled_old_socket_cannot_hold_the_new_channel_indefinitely
    pub(super) async fn register_link_with_fence(
        &self,
        key: (RuntimeHandle, AgentSlot),
        epochs: (u64, u64),
        opened: OpenedBridge,
        ownership: Option<Arc<ownership::ReceiverLease>>,
        mut authority: Option<LinkAuthority>,
        verified: Option<VerifiedAttachment>,
    ) -> crate::Result<ConversationChannel> {
        let OpenedBridge {
            channel,
            bridge,
            reader,
            relay,
        } = opened;
        let reader_abort = reader.abort_handle();
        let relay_abort = relay.abort_handle();
        let (id, replaced) = {
            let mut state = self.state.lock().await;
            let current = (
                state.runtime_epochs.get(&key.0).copied().unwrap_or(0),
                state.slot_epochs.get(&key).copied().unwrap_or(0),
            );
            let published = match link_registration_route(
                current,
                epochs,
                verified,
                authority.and_then(|link| link.receipt_domain),
            ) {
                RegistrationRoute::Refuse => Err(()),
                RegistrationRoute::Verify(proof) => state.publish_verified(&key, proof),
                RegistrationRoute::Existing(domain) => Ok(domain),
            };
            let Ok(domain) = published else {
                drop(state);
                bridge.retire().await;
                reader_abort.abort();
                relay_abort.abort();
                return Err(AdapterError::Unavailable(
                    "agent link was closed or retired while opening".into(),
                ));
            };
            if let Some(authority) = &mut authority {
                authority.receipt_domain = domain;
            }
            // A slower Ready obtained before this registration cannot replace it.
            state.advance_slot_epoch(&key);
            state.next_link_id = next_link_id(state.next_link_id);
            let id = state.next_link_id;
            if let Some(order) = state.attachment_order.get_mut(&key) {
                order.clear_invalidated_link();
            }
            let replaced = state.links.insert(
                key.clone(),
                ActiveLink {
                    id,
                    authority,
                    bridge: Arc::clone(&bridge),
                    reader: reader_abort,
                    relay: relay_abort,
                    _ownership: ownership,
                },
            );
            (id, replaced)
        };
        // Once published, the new reader must own its cleanup before any await.
        let state = Arc::clone(&self.state);
        tokio::spawn(async move {
            let _ = reader.await;
            relay.abort();
            let _ = relay.await;
            bridge.retire().await;
            let mut state = state.lock().await;
            if link_registration_cleanup_matches(state.links.get(&key).map(|active| active.id), id)
            {
                if let Some(order) = state.attachment_order.get_mut(&key) {
                    order.clear_invalidated_link();
                }
                state.links.remove(&key);
            }
        });
        if let Some(replaced) = replaced {
            // A cancelled opener must not interrupt the old socket's shutdown.
            let _ = tokio::spawn(async move {
                let _ = tokio::time::timeout(Duration::from_secs(2), replaced.stop()).await;
            })
            .await;
        }
        Ok(channel)
    }
}

#[cfg(test)]
#[path = "provider_link_registration_tests.rs"]
mod tests;
