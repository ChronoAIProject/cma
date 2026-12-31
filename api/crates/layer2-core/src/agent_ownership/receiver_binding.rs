//! Content-free observations for advisory retry episodes, never ownership proof.
use super::Authority;
use cma_operation_runner::ownership::{
    receiver_handshake_action, ReceiverHandshake, ReceiverHandshakeAction,
};
use sha2::{Digest, Sha256};

impl Authority {
    pub(super) fn receiver_binding(&self) -> Option<([u8; 32], bool)> {
        let receivers = self.receivers.lock().unwrap();
        if receivers.is_empty() {
            return None;
        }
        let confirmed = self.confirmed_receivers.lock().unwrap();
        let mut hash = Sha256::new();
        for identity in receivers.keys() {
            hash.update((identity.len() as u64).to_be_bytes());
            hash.update(identity.as_bytes());
        }
        Some((
            hash.finalize().into(),
            receivers.keys().all(|key| confirmed.contains(key)),
        ))
    }

    // formal: blocked — The locked registry and acknowledgement set bind the change to the sampled identity. | receiver_handshake_only_confirms_a_current_registered_identity
    pub(super) fn confirm_receiver_binding(&self, identity: &str) {
        let receivers = self.receivers.lock().unwrap();
        let current = self.is_current();
        let action = receiver_handshake_action(ReceiverHandshake::AcknowledgeConfirmation {
            current,
            registered: current && receivers.contains_key(identity),
        });
        if action == ReceiverHandshakeAction::RecordAcknowledgement {
            self.confirmed_receivers
                .lock()
                .unwrap()
                .insert(identity.to_owned());
        }
    }
}
