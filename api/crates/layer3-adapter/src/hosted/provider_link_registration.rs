//! Publish the confirmed receipt and replace the exact live link under the same lock.
use super::*;

impl ProviderHostedControlTransport {
    pub(super) async fn register_link_with_fence(
        &self,
        key: (RuntimeHandle, AgentSlot),
        epochs: (u64, u64),
        opened: OpenedBridge,
        ownership: Option<Arc<ownership::ReceiverLease>>,
        mut authority: Option<LinkAuthority>,
        verified: Option<AttachmentReceipt>,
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
            let superseded = verified.as_ref().is_some_and(|proof| {
                let stream = &proof.stream;
                let known = state.attachment_receipts.contains_key(&key)
                    || state
                        .attachment_order
                        .get(&key)
                        .is_some_and(|order| order.accepted.is_some());
                known
                    && !state
                        .attachment_receipts
                        .get(&key)
                        .is_some_and(|receipt| Arc::ptr_eq(&receipt.stream, stream))
                    && state
                        .attachment_order
                        .get(&key)
                        .and_then(|entry| entry.open_candidate(stream))
                        .is_none()
            });
            if current != epochs || superseded {
                drop(state);
                bridge.retire().await;
                reader_abort.abort();
                relay_abort.abort();
                return Err(AdapterError::Unavailable(
                    "agent link was closed or retired while opening".into(),
                ));
            }
            if let Some(proof) = verified {
                if let Some((domain, receipt)) = state
                    .attachment_order
                    .get_mut(&key)
                    .and_then(|entry| entry.confirm(&proof.stream))
                {
                    if let Some(authority) = &mut authority {
                        authority.receipt_domain = Some(domain);
                    }
                    state.attachment_receipts.insert(key.clone(), receipt);
                } else {
                    // A fresh manager can attach from durable identity before it sees any mutation.
                    state
                        .attachment_receipts
                        .entry(key.clone())
                        .or_insert(proof);
                }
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
