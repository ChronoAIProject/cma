//! Per-receiver containment of transient receiver housekeeping failures (#3069).
//!
//! A receiver handoff that fails with `Unavailable` has already revoked its
//! local authority and kept its durable lease: `OwnershipCoordinator::handoff`
//! releases the lease only after the receiving runtime confirms revocation.
//! Receiver unavailability is always contained. The receiver stays fenced and
//! is retried on later housekeeping ticks while healthy owners keep serving.
//! The receiver-only rollout policy also contains unavailable lease releases.
use cma_operation_runner::receiver::{
    receiver_custody_retry, receiver_retry_batch, require_retryable, HandoffFailure,
    RETRIES_PER_PASS,
};
use layer2_core::agent_ownership::{
    Authority, BackgroundHandoffError, OwnershipCoordinator, OwnershipError, OwnershipToken,
};
use layer2_core::AgentId;
use std::{
    collections::BTreeMap,
    future::Future,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
};

#[derive(Default)]
pub(super) struct ContainedHandoffs {
    contain_release_failures: AtomicBool,
    cursor: AtomicUsize,
    pending: Mutex<BTreeMap<AgentId, Arc<Authority>>>,
}

impl ContainedHandoffs {
    pub(super) fn enable(&self) {
        self.contain_release_failures.store(true, Ordering::Release);
    }

    /// Keep a transiently failed receiver for retry, or return the error.
    pub(super) fn contain(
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

    // formal: blocked — Convert the legacy handoff enum and sample the atomic rollout flag; the runner decides the refusal. | receiver_retry_preserves_the_reason_and_distinguishes_release_failures
    fn require_retryable(
        &self,
        error: BackgroundHandoffError,
    ) -> Result<OwnershipError, OwnershipError> {
        let (failure, policy_enabled) = match error {
            BackgroundHandoffError::ReceiverUnavailable(detail) => {
                (HandoffFailure::ReceiverUnavailable(detail), false)
            }
            BackgroundHandoffError::Ownership(error) => {
                let policy_enabled = matches!(error, OwnershipError::Unavailable(_))
                    && self.contain_release_failures.load(Ordering::Acquire);
                (HandoffFailure::Ownership(error), policy_enabled)
            }
        };
        require_retryable(failure, policy_enabled)
    }

    pub(super) fn contains(&self, authority: &Arc<Authority>) -> bool {
        self.pending
            .lock()
            .unwrap()
            .get(&authority.token.agent_id)
            .is_some_and(|current| Arc::ptr_eq(current, authority))
    }

    #[cfg(test)]
    pub(super) fn pending(&self) -> usize {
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
    // formal: blocked — The map lock and coordinator observations supply the proved retry decisions. | unavailable_custody_read_still_retries_without_dropping_the_entry
    pub(super) async fn retry<F, Fut>(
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
            let retained = owned.iter().any(|current| Arc::ptr_eq(current, &authority));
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
                if pending
                    .get(&id)
                    .is_some_and(|current| Arc::ptr_eq(current, &authority))
                {
                    pending.remove(&id);
                }
                completed.push(authority.token.clone());
            }
        }
        Ok(completed)
    }
}

#[cfg(test)]
#[path = "containment_tests.rs"]
mod tests;
