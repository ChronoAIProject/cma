//! Test helpers for the original provider attachment-receipt cache.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, OnceLock},
};

use cma_runtime_wire::{runtime::RuntimeHandle, AgentSlot};
use tokio::sync::Mutex as AsyncMutex;

use crate::hosted::{
    hosted_control_transport::HostedAttachmentIdentity,
    provider_attachment_order::AttachmentReceipt,
};

type Key = (RuntimeHandle, AgentSlot);

// formal: blocked — Inspect only the fixture's original runtime and slot receipt. | Tokio Mutex and BTreeMap lookup | Preserve the exact stored identity and the absent result. | hosted::provider_transport::tests::attachment_order::registration::stop_requires_the_agent_fence_domain_to_close_a_proved_link
pub async fn cached_attachment_receipt<T>(
    state: &AsyncMutex<T>,
    cache: impl FnOnce(&T) -> &BTreeMap<Key, AttachmentReceipt>,
    handle: &RuntimeHandle,
    slot: &AgentSlot,
) -> Option<HostedAttachmentIdentity> {
    cache(&*state.lock().await)
        .get(&(handle.clone(), slot.clone()))
        .map(|entry| entry.identity.clone())
}

// formal: blocked — Remove only the fixture's original runtime and slot receipt. | Tokio Mutex and BTreeMap removal | Return the exact removed identity, with no replacement receipt. | hosted::provider_transport::tests::attachment_order::registration::stop_requires_the_agent_fence_domain_to_close_a_proved_link
pub async fn remove_attachment_receipt<T>(
    state: &AsyncMutex<T>,
    cache: impl FnOnce(&mut T) -> &mut BTreeMap<Key, AttachmentReceipt>,
    handle: &RuntimeHandle,
    slot: &AgentSlot,
) -> Option<HostedAttachmentIdentity> {
    cache(&mut *state.lock().await)
        .remove(&(handle.clone(), slot.clone()))
        .map(|entry| entry.identity)
}

// formal: blocked — Seed the exact fixture identity with a fresh unpublished stream. | Tokio Mutex and BTreeMap insertion | Place the supplied identity under the exact runtime and slot key. | hosted::provider_transport::tests::attachment_order::registration::stop_requires_the_agent_fence_domain_to_close_a_proved_link
pub async fn insert_attachment_receipt<T>(
    state: &AsyncMutex<T>,
    cache: impl FnOnce(&mut T) -> &mut BTreeMap<Key, AttachmentReceipt>,
    handle: &RuntimeHandle,
    slot: &AgentSlot,
    identity: HostedAttachmentIdentity,
) {
    cache(&mut *state.lock().await).insert(
        (handle.clone(), slot.clone()),
        AttachmentReceipt {
            identity,
            stream: Arc::new(OnceLock::new()),
        },
    );
}

// formal: blocked — Inspect the exact fixture runtime and slot lookup count. | Rust Mutex and BTreeMap lookup | Preserve the observed value and the original zero default. | hosted::provider_transport::tests::attachment_order::registration::stop_requires_the_agent_fence_domain_to_close_a_proved_link
pub fn attachment_identity_lookup_count(
    lookups: &Mutex<BTreeMap<Key, usize>>,
    handle: &RuntimeHandle,
    slot: &AgentSlot,
) -> usize {
    lookups
        .lock()
        .unwrap()
        .get(&(handle.clone(), slot.clone()))
        .copied()
        .unwrap_or(0)
}
