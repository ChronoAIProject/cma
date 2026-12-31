//! Per-receiver containment of transient receiver housekeeping failures (#3069).
//!
//! A receiver handoff that fails with `Unavailable` has already revoked its
//! local authority and kept its durable lease: `OwnershipCoordinator::handoff`
//! releases the lease only after the receiving runtime confirms revocation.
//! Receiver unavailability is always contained. The receiver stays fenced and
//! is retried on later housekeeping ticks while healthy owners keep serving.
//! The receiver-only rollout policy also contains unavailable lease releases.
use super::cleanup_pacing::{handoff_retry_evidence, BackgroundHandoffError};
use super::{slot_retains_authority, Authority, OwnershipCoordinator, OwnershipError, OwnershipToken};
use crate::receiver::{
    receiver_custody_retry, receiver_retry_batch, require_retryable, RETRIES_PER_PASS,
};
use cma_types::AgentId;
use std::{
    collections::BTreeMap,
    future::Future,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
};

#[derive(Default)]
pub struct ContainedHandoffs {
    contain_release_failures: AtomicBool,
    cursor: AtomicUsize,
    pending: Mutex<BTreeMap<AgentId, Arc<Authority>>>,
}

impl ContainedHandoffs {
    // formal: no decision — Enable the existing release-failure policy atomically.
    pub fn enable(&self) {
        self.contain_release_failures.store(true, Ordering::Release);
    }

    /// Keep a transiently failed receiver for retry, or return the error.
    // formal: core — On proved retry eligibility, report the failure and retain the exact authority under the map lock. | receiver::require_retryable
    pub fn contain(
        &self,
        stage: &'static str,
        authority: &Arc<Authority>,
        error: BackgroundHandoffError,
    ) -> Result<(), OwnershipError> {
        let error = self.require_retryable(error)?;
        authority.log_receiver_handoff_failure(
            stage,
            &error,
            "Receiver handoff unavailable; receiver stays fenced and is retried",
        );
        self.pending
            .lock()
            .unwrap()
            .insert(authority.token.agent_id.clone(), authority.clone());
        Ok(())
    }

    // formal: core — Take the atomic policy sample only for the checked release-unavailability case. | agent_ownership::cleanup_pacing::handoff_retry_evidence, receiver::require_retryable
    fn require_retryable(
        &self,
        error: BackgroundHandoffError,
    ) -> Result<OwnershipError, OwnershipError> {
        let (failure, sample_release_policy) = handoff_retry_evidence(error);
        let policy_enabled =
            sample_release_policy && self.contain_release_failures.load(Ordering::Acquire);
        require_retryable(failure, policy_enabled)
    }

    // formal: core — Sample the retained allocation under the map lock. | agent_ownership::coordinator_slot::slot_retains_authority
    pub fn contains(&self, authority: &Arc<Authority>) -> bool {
        let pending = self.pending.lock().unwrap();
        let retained = pending
            .get(&authority.token.agent_id)
            .map(|current| Arc::as_ptr(current).addr());
        slot_retains_authority(retained, Arc::as_ptr(authority).addr())
    }

    /// Count the entries pending at the sampled instant.
    // formal: no decision — Read the pending map size under its lock.
    pub fn pending(&self) -> usize {
        self.pending.lock().unwrap().len()
    }

    /// Retry a bounded set of contained receivers through `handoff`.
    ///
    /// An entry whose exact authority the coordinator no longer owns is
    /// dropped: a later acquisition replaced it or its release completed.
    /// Before each retry, an entry whose token no longer holds a live durable
    /// lease is forgotten, so this process can acquire the Agent again just as
    /// a restart would allow. A deferred handoff or a retryable failure retains
    /// the entry. Other handoff failures propagate. Returned tokens identify
    /// the exact housekeeping timers that can be cleared.
    // formal: core — Rotate the locked batch, check the exact retained allocation and durable custody, then await only the selected handoffs and remove completed allocations under the map lock. | receiver::receiver_retry_batch, receiver::receiver_custody_retry, agent_ownership::coordinator_slot::slot_retains_authority
    pub async fn retry<F, Fut>(
        &self,
        coordinator: &OwnershipCoordinator,
        mut handoff: F,
    ) -> Result<Vec<OwnershipToken>, OwnershipError>
    where
        F: FnMut(Arc<Authority>) -> Fut,
        Fut: Future<Output = Result<bool, BackgroundHandoffError>>,
    {
        let batch: Vec<_> = {
            let pending = self.pending.lock().unwrap();
            if pending.is_empty() {
                return Ok(Vec::new());
            }
            // Rotate so a few persistently failing receivers cannot starve others.
            let cursor = self.cursor.fetch_add(RETRIES_PER_PASS, Ordering::Relaxed);
            let plan = receiver_retry_batch(cursor, pending.len()).expect("pending is nonempty");
            pending
                .values()
                .cycle()
                .skip(plan.start)
                .take(plan.count)
                .cloned()
                .collect()
        };
        let owned = coordinator.owned().await;
        let mut completed = Vec::new();
        for authority in batch {
            let id = authority.token.agent_id.clone();
            let address = Arc::as_ptr(&authority).addr();
            let retained = owned
                .iter()
                .any(|current| slot_retains_authority(Some(Arc::as_ptr(current).addr()), address));
            let done = if !retained {
                true
            } else {
                // Lease custody first: it is checked on every pass, unpaced.
                let observed = coordinator.forget_unconfirmed_retirement(&authority).await;
                if receiver_custody_retry(observed)? {
                    match handoff(authority.clone()).await {
                        Ok(done) => done,
                        Err(error) => {
                            self.require_retryable(error)?;
                            false
                        }
                    }
                } else {
                    true
                }
            };
            if done {
                let mut pending = self.pending.lock().unwrap();
                let retained = pending.get(&id).map(|current| Arc::as_ptr(current).addr());
                if slot_retains_authority(retained, address) {
                    pending.remove(&id);
                }
                completed.push(authority.token.clone());
            }
        }
        Ok(completed)
    }
}

#[cfg(test)]
#[path = "receiver_containment_tests.rs"]
mod tests;
