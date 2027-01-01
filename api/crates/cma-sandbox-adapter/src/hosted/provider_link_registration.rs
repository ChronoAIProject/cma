//! Publish a confirmed receipt under the original transport state's lock.
use std::{collections::BTreeMap, sync::Arc};
use cma_runtime_wire::{runtime::RuntimeHandle, AgentSlot};
use super::provider_attachment_order::{AttachmentDomain, AttachmentOrder, AttachmentReceipt};
use super::link_registration_policy::{link_retained_receipt_allowed, link_unseen_orders_match};

pub struct VerifiedAttachment {
    pub receipt: AttachmentReceipt,
    // Unseen durable operations have no local pin. Fence changes during their dial.
    pub unseen_at: Option<[(u64, u64); 2]>,
}

// formal: blocked — Publish the confirmed receipt only under the original observed attachment identity. | Rust BTreeMap and Arc pointer observation | Apply the exact order and retained stream/fence rules before replacing a receipt. | link_registration::actual_receipt_publication_refuses_displaced_orders_and_streams
pub fn publish_verified(
    key: &(RuntimeHandle, AgentSlot),
    orders: &mut BTreeMap<(RuntimeHandle, AgentSlot), AttachmentOrder>,
    receipts: &mut BTreeMap<(RuntimeHandle, AgentSlot), AttachmentReceipt>,
    verified: VerifiedAttachment,
) -> Result<Option<AttachmentDomain>, ()> {
    let proof = verified.receipt;
    let order = orders.get_mut(key);
    if let Some(observed) = verified.unseen_at {
        if !link_unseen_orders_match(
            order
                .as_deref()
                .map(AttachmentOrder::latest_orders)
                .unwrap_or_default(),
            observed,
        ) {
            return Err(());
        }
        if let Some(order) = order {
            order.accepted = None;
            order.selected_domain = None;
        }
        receipts.insert(key.clone(), proof);
        return Ok(None);
    }
    if let Some((domain, receipt)) = order.and_then(|entry| entry.confirm(&proof)) {
        receipts.insert(key.clone(), receipt);
        return Ok(Some(domain));
    }
    let current = receipts.get(key).ok_or(())?;
    if !link_retained_receipt_allowed(
        Arc::ptr_eq(&current.stream, &proof.stream),
        current.identity.authority_fence,
        proof.identity.authority_fence,
    ) {
        return Err(());
    }
    Ok(orders
        .get(key)
        .and_then(|entry| entry.selected_domain))
}
