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
    sealed: AtomicBool,
}

impl OuterOperationCompletion {
    pub fn new(
        claim: OperationClaim,
        outcome: Vec<u8>,
        expected_command_key_sha256: String,
    ) -> Arc<Self> {
        Arc::new(Self {
            claim,
            outcome,
            expected_command_key_sha256,
            sealed: AtomicBool::new(false),
        })
    }

    pub fn claim(&self) -> &OperationClaim {
        &self.claim
    }

    pub fn outcome(&self) -> &[u8] {
        &self.outcome
    }

    pub fn reset_attempt(&self) {
        self.sealed.store(false, Ordering::SeqCst);
    }

    pub fn mark_sealed(&self) {
        self.sealed.store(true, Ordering::SeqCst);
    }

    pub fn is_sealed(&self) -> bool {
        self.sealed.load(Ordering::SeqCst)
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

pub(in crate::sandbox::agent_io) fn clear_current_outer_completion_sealed() {
    let _ = OUTER_OPERATION_COMPLETION.try_with(|completion| completion.reset_attempt());
}
