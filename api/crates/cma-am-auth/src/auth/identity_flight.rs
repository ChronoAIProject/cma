//! Process-local invalidation fences; no verification result is retained here.
use ring::{hmac, rand::SystemRandom};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex, Weak,
    },
};

use super::{
    identity::VerifiedSubject,
    identity_evidence::{self, EvidenceScope, EvidenceStamp},
    verification_error::ProviderVerificationError,
};

const CAPACITY: usize = 1024;
const PRUNE_EVERY: usize = 64;
pub(super) type TokenHash = [u8; 32];
pub(super) type Epoch = Arc<TokenEpoch>;
type Introspection = tokio::sync::OnceCell<Result<serde_json::Value, ProviderVerificationError>>;

#[derive(Default)]
pub(super) struct TokenEpoch {
    introspection: Mutex<Option<(String, bool, Weak<Introspection>)>>,
}

impl TokenEpoch {
    // The outer cookie and bearer flights have different custody requirements.
    // Only join the common provider read while it is still in progress.
    pub(super) fn introspection(&self, endpoint: &str, profile: bool) -> Arc<Introspection> {
        let mut current = self.introspection.lock().expect("identity introspection");
        if let Some((url, with_profile, pending)) = current.as_ref() {
            if url == endpoint && *with_profile != profile {
                if let Some(flight) = pending.upgrade().filter(|flight| !flight.initialized()) {
                    return flight;
                }
            }
        }
        let flight = Arc::new(Introspection::new());
        *current = Some((endpoint.to_owned(), profile, Arc::downgrade(&flight)));
        flight
    }
}

pub(super) trait IdentityStore: Send + Sync {
    fn key(&self, token: &str) -> TokenHash;
    fn token_epoch(&self, key: &TokenHash) -> Option<Epoch>;
    fn token_current(&self, key: &TokenHash, epoch: &Epoch) -> bool;
    fn evidence_stamp(
        &self,
        key: &TokenHash,
        scope: EvidenceScope<'_>,
        evidence: &VerifiedSubject,
    ) -> Result<EvidenceStamp, ProviderVerificationError>;
    fn finish_verification(
        &self,
        key: &TokenHash,
        epoch: &Epoch,
        stamp: &EvidenceStamp,
    ) -> Option<Epoch>;
    fn invalidate_token(&self, token: &str);
    fn invalidate_epoch(&self, key: &TokenHash, epoch: &Epoch);
    fn clear(&self);
    #[cfg(any(test, feature = "test-support"))]
    fn active_receipts(&self) -> usize;
}

struct Entry {
    epoch: Weak<TokenEpoch>,
    stamp: Option<EvidenceStamp>,
}

pub(super) struct MemoryIdentityStore {
    key: hmac::Key,
    capacity: usize,
    epoch_ops: AtomicUsize,
    epochs: Mutex<HashMap<TokenHash, Entry>>,
}

impl Default for MemoryIdentityStore {
    fn default() -> Self {
        Self::new(CAPACITY)
    }
}

impl MemoryIdentityStore {
    fn new(capacity: usize) -> Self {
        Self {
            key: hmac::Key::generate(hmac::HMAC_SHA256, &SystemRandom::new())
                .expect("operating system randomness is required for identity hashing"),
            capacity,
            epoch_ops: AtomicUsize::new(0),
            epochs: Mutex::new(HashMap::new()),
        }
    }
}

impl IdentityStore for MemoryIdentityStore {
    fn key(&self, token: &str) -> TokenHash {
        let mut context = hmac::Context::with_key(&self.key);
        context.update(b"cma-identity-flight-v1\0");
        context.update(token.as_bytes());
        context.sign().as_ref().try_into().expect("SHA-256 length")
    }

    fn token_epoch(&self, key: &TokenHash) -> Option<Epoch> {
        let periodic_prune = self
            .epoch_ops
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_add(1)
            .is_multiple_of(PRUNE_EVERY);
        let mut epochs = self.epochs.lock().expect("identity fence lock");
        if let Some(epoch) = epochs.get(key).and_then(|entry| entry.epoch.upgrade()) {
            if periodic_prune && epochs.len() >= PRUNE_EVERY {
                epochs.retain(|_, entry| entry.epoch.strong_count() > 0);
            }
            return Some(epoch);
        }
        if epochs.len() >= self.capacity || (periodic_prune && epochs.len() >= PRUNE_EVERY) {
            epochs.retain(|_, entry| entry.epoch.strong_count() > 0);
        }
        if epochs.len() >= self.capacity {
            return None;
        }
        let epoch = Epoch::default();
        epochs.insert(
            *key,
            Entry {
                epoch: Arc::downgrade(&epoch),
                stamp: None,
            },
        );
        Some(epoch)
    }

    fn token_current(&self, key: &TokenHash, epoch: &Epoch) -> bool {
        self.epochs
            .lock()
            .expect("identity fence lock")
            .get(key)
            .is_some_and(|current| current.epoch.ptr_eq(&Arc::downgrade(epoch)))
    }

    fn evidence_stamp(
        &self,
        key: &TokenHash,
        scope: EvidenceScope<'_>,
        evidence: &VerifiedSubject,
    ) -> Result<EvidenceStamp, ProviderVerificationError> {
        identity_evidence::stamp(&self.key, key, scope, evidence)
    }

    fn finish_verification(
        &self,
        key: &TokenHash,
        epoch: &Epoch,
        stamp: &EvidenceStamp,
    ) -> Option<Epoch> {
        let mut epochs = self.epochs.lock().expect("identity fence lock");
        let current = epochs.get_mut(key)?;
        // Check capture identity before equality: revocation and A→B→A must
        // never let a stale publisher adopt or resurrect replacement authority.
        if !current.epoch.ptr_eq(&Arc::downgrade(epoch)) {
            return None;
        }
        if current
            .stamp
            .as_ref()
            .is_none_or(|previous| previous == stamp)
        {
            current.stamp = Some(stamp.clone());
            return Some(epoch.clone());
        }
        let completed = Epoch::default();
        *current = Entry {
            epoch: Arc::downgrade(&completed),
            stamp: Some(stamp.clone()),
        };
        Some(completed)
    }

    fn invalidate_token(&self, token: &str) {
        let key = self.key(token);
        self.epochs
            .lock()
            .expect("identity fence lock")
            .remove(&key);
    }

    fn invalidate_epoch(&self, key: &TokenHash, epoch: &Epoch) {
        let mut epochs = self.epochs.lock().expect("identity fence lock");
        if epochs
            .get(key)
            .is_some_and(|entry| entry.epoch.ptr_eq(&Arc::downgrade(epoch)))
        {
            epochs.remove(key);
        }
    }

    fn clear(&self) {
        self.epochs.lock().expect("identity fence lock").clear();
    }

    #[cfg(any(test, feature = "test-support"))]
    fn active_receipts(&self) -> usize {
        self.epochs
            .lock()
            .expect("identity fence lock")
            .values()
            .filter(|entry| entry.epoch.strong_count() > 0)
            .count()
    }
}

#[cfg(test)]
#[path = "identity_flight_tests.rs"]
mod tests;
