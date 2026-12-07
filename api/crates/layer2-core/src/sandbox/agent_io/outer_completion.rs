//! Request-scoped outer idempotency claim completion folded into a single
//! reservation transaction when the backing command store shares durability.

use std::{
    future::Future,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

use crate::OperationClaim;

/// Outer idempotency claim and pre-encoded replay outcome eligible to be
/// sealed atomically inside the command reservation transaction.
pub struct OuterOperationCompletion {
    claim: OperationClaim,
    outcome: Vec<u8>,
    expected_command_key_sha256: String,
    fresh_insert: bool,
    sealed: AtomicBool,
    fallback: AtomicBool,
    reservation_attempted: AtomicBool,
}

impl OuterOperationCompletion {
    pub fn new(
        claim: OperationClaim,
        outcome: Vec<u8>,
        expected_command_key_sha256: String,
    ) -> Arc<Self> {
        Self::with_mode(claim, outcome, expected_command_key_sha256, false)
    }

    pub fn new_fresh_insert(
        claim: OperationClaim,
        outcome: Vec<u8>,
        expected_command_key_sha256: String,
    ) -> Arc<Self> {
        Self::with_mode(claim, outcome, expected_command_key_sha256, true)
    }

    fn with_mode(
        claim: OperationClaim,
        outcome: Vec<u8>,
        expected_command_key_sha256: String,
        fresh_insert: bool,
    ) -> Arc<Self> {
        Arc::new(Self {
            claim,
            outcome,
            expected_command_key_sha256,
            fresh_insert,
            sealed: AtomicBool::new(false),
            fallback: AtomicBool::new(false),
            reservation_attempted: AtomicBool::new(false),
        })
    }

    pub fn claim(&self) -> &OperationClaim {
        &self.claim
    }

    pub fn outcome(&self) -> &[u8] {
        &self.outcome
    }

    pub fn is_fresh_insert(&self) -> bool {
        self.fresh_insert
    }

    pub fn reset_attempt(&self) {
        self.sealed.store(false, Ordering::SeqCst);
        self.fallback.store(false, Ordering::SeqCst);
    }

    pub fn mark_reservation_attempted(&self) {
        self.reservation_attempted.store(true, Ordering::SeqCst);
    }

    pub fn was_reservation_attempted(&self) -> bool {
        self.reservation_attempted.load(Ordering::SeqCst)
    }

    pub fn mark_sealed(&self) {
        self.sealed.store(true, Ordering::SeqCst);
    }

    pub fn clear_sealed(&self) {
        self.sealed.store(false, Ordering::SeqCst);
    }

    pub fn is_sealed(&self) -> bool {
        self.sealed.load(Ordering::SeqCst)
    }

    pub fn mark_fallback(&self) {
        self.sealed.store(false, Ordering::SeqCst);
        self.fallback.store(true, Ordering::SeqCst);
    }

    pub fn needs_fallback(&self) -> bool {
        self.fallback.load(Ordering::SeqCst)
    }
}

tokio::task_local! {
    static OUTER_OPERATION_COMPLETION: Arc<OuterOperationCompletion>;
}

pub async fn scope_outer_operation_completion<F: Future>(
    completion: Arc<OuterOperationCompletion>,
    future: F,
) -> F::Output {
    OUTER_OPERATION_COMPLETION.scope(completion, future).await
}

pub fn current_outer_operation_completion(
    command_key_sha256: &str,
) -> Option<Arc<OuterOperationCompletion>> {
    OUTER_OPERATION_COMPLETION
        .try_with(|completion| {
            (completion.expected_command_key_sha256 == command_key_sha256)
                .then(|| completion.clone())
        })
        .ok()
        .flatten()
}

pub fn current_outer_completion_needs_fallback(command_key_sha256: &str) -> bool {
    current_outer_operation_completion(command_key_sha256)
        .is_some_and(|completion| completion.needs_fallback())
}

pub(in crate::sandbox::agent_io) fn clear_current_outer_completion_sealed() {
    let _ = OUTER_OPERATION_COMPLETION.try_with(|completion| completion.clear_sealed());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SubjectId;
    use std::time::{Duration, SystemTime};

    #[tokio::test]
    async fn fresh_insert_state_transitions_preserve_fallback_across_clear_sealed() {
        let claim = OperationClaim::new(
            SubjectId::new("owner-1"),
            "agent:input:agt_1",
            "key-1",
            [7_u8; 32],
            SystemTime::now() + Duration::from_secs(120),
            Duration::from_secs(86_400),
        );
        let completion = OuterOperationCompletion::new_fresh_insert(
            claim,
            b"{\"queued\":true}".to_vec(),
            "k".into(),
        );
        assert!(completion.is_fresh_insert());
        assert!(!completion.was_reservation_attempted());
        assert!(!completion.is_sealed());
        assert!(!completion.needs_fallback());

        scope_outer_operation_completion(completion.clone(), async {
            assert!(current_outer_operation_completion("other").is_none());
            let current = current_outer_operation_completion("k").unwrap();
            current.mark_reservation_attempted();
            current.mark_sealed();
            assert!(current.is_sealed());
            current.mark_fallback();
            assert!(!current.is_sealed());
            assert!(current_outer_completion_needs_fallback("k"));
            clear_current_outer_completion_sealed();
            assert!(current_outer_completion_needs_fallback("k"));
            assert!(current.was_reservation_attempted());
            current.reset_attempt();
            assert!(!current.is_sealed());
            assert!(!current.needs_fallback());
            assert!(current.was_reservation_attempted());
        })
        .await;
    }
}
