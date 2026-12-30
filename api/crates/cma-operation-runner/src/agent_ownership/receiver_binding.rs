//! Content-free observations for advisory retry episodes, never ownership proof.
use crate::ownership::{receiver_handshake_action, ReceiverHandshake, ReceiverHandshakeAction};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receiver_binding_spec.rs");

// Rule — Frame every receiver name with its exact byte length, encoded as eight big-endian bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_identity_prefix_result(byte_len, result)))]
pub fn receiver_identity_prefix(byte_len: u64) -> [u8; 8] {
    let first = (byte_len >> 56) as u8;
    let second = (byte_len >> 48) as u8;
    let third = (byte_len >> 40) as u8;
    let fourth = (byte_len >> 32) as u8;
    let fifth = (byte_len >> 24) as u8;
    let sixth = (byte_len >> 16) as u8;
    let seventh = (byte_len >> 8) as u8;
    let eighth = byte_len as u8;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(((first as u64) << 56)
            | ((second as u64) << 48)
            | ((third as u64) << 40)
            | ((fourth as u64) << 32)
            | ((fifth as u64) << 24)
            | ((sixth as u64) << 16)
            | ((seventh as u64) << 8)
            | (eighth as u64) == byte_len) by (bit_vector)
            requires first == (byte_len >> 56) as u8, second == (byte_len >> 48) as u8,
                third == (byte_len >> 40) as u8, fourth == (byte_len >> 32) as u8,
                fifth == (byte_len >> 24) as u8, sixth == (byte_len >> 16) as u8,
                seventh == (byte_len >> 8) as u8, eighth == byte_len as u8;
    }
    [first, second, third, fourth, fifth, sixth, seventh, eighth]
}

// Rule — A receiver registry is fully acknowledged exactly when its complete prefix is acknowledged.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_confirmation_prefix_result(confirmed_count, registered_count, result)))]
pub fn receiver_confirmation_prefix_complete(
    confirmed_count: usize,
    registered_count: usize,
) -> bool {
    confirmed_count == registered_count
}

// formal: blocked — Read the two locked receiver sets in registry order, use receiver_identity_prefix with SHA-256, then apply receiver_confirmation_prefix_complete. | receiver_binding_preserves_registry_order_and_acknowledgements
pub fn receiver_binding<R>(
    receivers: &Mutex<BTreeMap<String, R>>,
    confirmed: &Mutex<BTreeSet<String>>,
) -> Option<([u8; 32], bool)> {
    let receivers = receivers.lock().unwrap();
    if receivers.is_empty() {
        return None;
    }
    let confirmed = confirmed.lock().unwrap();
    let mut hash = Sha256::new();
    for identity in receivers.keys() {
        hash.update(receiver_identity_prefix(identity.len() as u64));
        hash.update(identity.as_bytes());
    }
    let digest = hash.finalize().into();
    let confirmed_count = receivers
        .keys()
        .take_while(|key| confirmed.contains(*key))
        .count();
    Some((
        digest,
        receiver_confirmation_prefix_complete(confirmed_count, receivers.len()),
    ))
}

// formal: blocked — Hold the registry lock across the live sample and use receiver_handshake_action before recording the exact acknowledgement under the second lock. | receiver_binding_preserves_registry_order_and_acknowledgements
pub fn confirm_receiver_binding<R>(
    receivers: &Mutex<BTreeMap<String, R>>,
    confirmed: &Mutex<BTreeSet<String>>,
    identity: &str,
    is_current: impl FnOnce() -> bool,
) {
    let receivers = receivers.lock().unwrap();
    let current = is_current();
    let action = receiver_handshake_action(ReceiverHandshake::AcknowledgeConfirmation {
        current,
        registered: receivers.contains_key(identity),
    });
    if action == ReceiverHandshakeAction::RecordAcknowledgement {
        confirmed.lock().unwrap().insert(identity.to_owned());
    }
}
