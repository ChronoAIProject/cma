//! Publish the confirmed receipt and replace the exact live link under the same lock.
use super::*;

pub(super) struct VerifiedAttachment {
    pub(super) receipt: AttachmentReceipt,
    // Unseen durable operations have no local pin. Fence changes during their dial.
    pub(super) unseen_at: Option<[(u64, u64); 2]>,
}

impl TransportState {
    fn publish_verified(
        &mut self,
        key: &(RuntimeHandle, AgentSlot),
        verified: VerifiedAttachment,
    ) -> Result<Option<AttachmentDomain>, ()> {
        let proof = verified.receipt;
        let order = self.attachment_order.get_mut(key);
        if let Some(observed) = verified.unseen_at {
            if order
                .as_deref()
                .map(AttachmentOrder::latest_orders)
                .unwrap_or_default()
                != observed
            {
                return Err(());
            }
            if let Some(order) = order {
                order.accepted = None;
                order.selected_domain = None;
            }
            self.attachment_receipts.insert(key.clone(), proof);
            return Ok(None);
        }
        if let Some((domain, receipt)) = order.and_then(|entry| entry.confirm(&proof)) {
            self.attachment_receipts.insert(key.clone(), receipt);
            return Ok(Some(domain));
        }
        let current = self.attachment_receipts.get(key).ok_or(())?;
        if !Arc::ptr_eq(&current.stream, &proof.stream)
            || proof.identity.authority_fence < current.identity.authority_fence
        {
            return Err(());
        }
        Ok(self
            .attachment_order
            .get(key)
            .and_then(|entry| entry.selected_domain))
    }
}

impl ProviderHostedControlTransport {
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
            let published = match verified {
                _ if current != epochs => Err(()),
                Some(proof) => state.publish_verified(&key, proof),
                None => Ok(authority.and_then(|link| link.receipt_domain)),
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
            state.next_link_id = state.next_link_id.wrapping_add(1).max(1);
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
            if state.links.get(&key).is_some_and(|active| active.id == id) {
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
