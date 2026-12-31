//! Local qualification hooks for the existing coordinator authority.

use cma_types::AgentId;
use sha2::{Digest, Sha256};

pub use layer3_adapter::owner_protocol::RevokeQualificationFault;

pub trait ReceiverRevokeQualification: Send + Sync {
    fn consume(&self) -> Option<RevokeQualificationFault>;
}

// formal: no decision — Hash one fixed label and the Agent ID.
pub fn agent_digest(agent: &AgentId) -> [u8; 32] {
    let mut encoder = Sha256::new();
    encoder.update(b"cma-qualification/agent/v1\0");
    encoder.update(agent.as_str().as_bytes());
    encoder.finalize().into()
}

/// Instrument only an already captured local renewal invocation.
pub trait RenewalHook: Send + Sync {
    fn selected(
        &self,
        authority: &std::sync::Arc<crate::agent_ownership::coordination::Authority>,
    ) -> bool;

    fn take_renewal(
        &self,
        authority: &std::sync::Arc<crate::agent_ownership::coordination::Authority>,
        window: crate::agent_ownership::coordination::RenewalWindow,
    ) -> Option<RenewalAttempt>;
}

pub(crate) type RenewalResult = Result<
    crate::agent_ownership::coordination::OwnershipLease,
    crate::agent_ownership::coordination::OwnershipError,
>;

pub struct RenewalAttempt {
    pub(crate) write: std::pin::Pin<Box<dyn std::future::Future<Output = RenewalResult> + Send>>,
    pub(crate) waiter: RenewalWaiter,
}

impl RenewalAttempt {
    // formal: no decision — Box the write and keep the callback of its caller.
    pub fn new(
        write: impl std::future::Future<Output = RenewalResult> + Send + 'static,
        on_caller_drop: impl FnOnce() + Send + 'static,
    ) -> Self {
        Self {
            write: Box::pin(write),
            waiter: RenewalWaiter(Some(Box::new(on_caller_drop))),
        }
    }
}

/// Dropping this waiter does not cancel or consume the store write.
pub(crate) struct RenewalWaiter(Option<Box<dyn FnOnce() + Send>>);

impl RenewalWaiter {
    // formal: core — Withhold an answer that the caller would accept, and return every other one. | tokio clock | The window keeps the time basis of the call. | ownership::same_owner
    pub(crate) async fn deliver(
        mut self,
        result: RenewalResult,
        window: crate::agent_ownership::coordination::RenewalWindow,
        token: &crate::agent_ownership::coordination::OwnershipToken,
    ) -> RenewalResult {
        let accepted = match &result {
            Ok(lease) => window.accepts(token, lease),
            Err(_) => false,
        };
        if accepted {
            std::future::pending::<()>().await;
        }
        self.0.take();
        result
    }
}

impl Drop for RenewalWaiter {
    // formal: blocked — Run the callback of a caller that left before its answer. | FnOnce | The option holds the callback until the answer is delivered. | a_waiter_reports_only_a_caller_that_left
    fn drop(&mut self) {
        if let Some(on_caller_drop) = self.0.take() {
            on_caller_drop();
        }
    }
}
