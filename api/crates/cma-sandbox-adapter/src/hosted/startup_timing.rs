//! Payload-free timings for the independent stages of opening a conversation.
use cma_runtime_wire::owner_protocol::TransportOwner;
use sha2::{Digest as _, Sha256};
use super::startup_timing_policy::{startup_cancelled, startup_outcome, StartupOutcome};
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

tokio::task_local! {
    static SUPERVISOR_OPERATION: String;
}

static STARTUP_ORDINAL: AtomicU64 = AtomicU64::new(0);

// formal: blocked — Scope the awaited operation under the digest of the supplied fence and identity. | SHA-256 and Tokio task-local scope | Preserve the exact original digest framing and future output. | startup_operation_keeps_the_original_digest_scope
pub async fn with_operation<F: Future>(identity: &str, fence: u64, open: F) -> F::Output {
    let mut hash = Sha256::new();
    hash.update(fence.to_be_bytes());
    hash.update(identity.as_bytes());
    let digest = format!("{:x}", hash.finalize());
    SUPERVISOR_OPERATION.scope(digest, open).await
}

/// Process-local correlation for an authenticated attachment. The ordinal
/// prevents a reply queued for an older socket from matching an inner RPC on
/// the new socket. The supervisor operation itself is never regenerated.
// formal: blocked — Supply the fixed attachment purpose to the original correlation digest. | SHA-256 and process-local atomic ordinal | Preserve the original owner observation and ID length. | startup_operation_keeps_the_original_digest_scope
pub fn attachment_id(owner: impl FnOnce() -> Option<TransportOwner>) -> String {
    attempt_id("acp-attachment", owner)
}

// formal: blocked — Encode the supplied namespace as its SHA-256 digest. | SHA-256 and hexadecimal formatting | The exact namespace is the only input. | startup_operation_keeps_the_original_digest_scope
pub fn initialize_id(namespace: &str) -> String {
    format!("{:x}", Sha256::digest(namespace.as_bytes()))
}

// formal: blocked — Frame the original purpose, PID, ordinal, optional owner and operation digest. | SHA-256, process ID, atomic ordinal and Tokio task-local scope | Retain the original read order and byte framing. | startup_operation_keeps_the_original_digest_scope
fn attempt_id(purpose: &str, observe_owner: impl FnOnce() -> Option<TransportOwner>) -> String {
    let ordinal = STARTUP_ORDINAL.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let mut digest = Sha256::new();
    digest.update(purpose.as_bytes());
    digest.update(pid.to_be_bytes());
    digest.update(ordinal.to_be_bytes());
    if let Some(owner) = observe_owner() {
        digest.update(owner.epoch.to_be_bytes());
        digest.update((owner.instance_id.len() as u64).to_be_bytes());
        digest.update(owner.instance_id.as_bytes());
    }
    let _ = SUPERVISOR_OPERATION.try_with(|operation| digest.update(operation.as_bytes()));
    // Keep the existing 36-byte budget for the attachment's RPC namespace.
    format!("{:x}", digest.finalize())[..36].to_owned()
}

pub struct StartupTiming {
    last: Instant,
    attempt_id: String,
    correlation_digest: Option<String>,
}

impl StartupTiming {
    // formal: no decision — Supply absent correlation and the original owner observer.
    pub fn new(owner: impl FnOnce() -> Option<TransportOwner>) -> Self {
        Self::with_correlation(None, owner)
    }

    // formal: no decision — Supply the exact captured correlation and owner observer.
    pub fn for_agent(correlation_digest: String, owner: impl FnOnce() -> Option<TransportOwner>) -> Self {
        Self::with_correlation(Some(correlation_digest), owner)
    }

    // formal: blocked — Store the supplied correlation with the original clock and attempt ID. | Monotonic clock and framed SHA-256 | Preserve both stored observations without changing their order. | nested_success_and_error_preserve_the_enclosing_clock_and_results
    fn with_correlation(correlation_digest: Option<String>, owner: impl FnOnce() -> Option<TransportOwner>) -> Self {
        Self {
            last: Instant::now(),
            attempt_id: attempt_id("startup-trace", owner),
            correlation_digest,
        }
    }

    // formal: blocked — Emit the original correlated or uncorrelated phase and advance the clock. | Monotonic clock and tracing | Option presence selects the existing trace fields. | nested_success_and_error_preserve_the_enclosing_clock_and_results
    pub fn completed(&mut self, phase: &'static str) {
        let now = Instant::now();
        let elapsed_ms = now.duration_since(self.last).as_millis();
        if let Some(correlation_digest) = &self.correlation_digest {
            tracing::info!(
                target: "layer3_adapter::hosted::startup_timing",
                parent: None,
                phase,
                elapsed_ms,
                attempt_id = %self.attempt_id,
                correlation_digest,
                "Conversation startup phase completed"
            );
        } else {
            tracing::info!(target: "layer3_adapter::hosted::startup_timing", phase, elapsed_ms, "Conversation startup phase completed");
        }
        self.last = now;
    }

    // formal: core — Return the original future result and report its checked completion outcome. | hosted::startup_timing_policy::startup_outcome
    pub async fn subphase<T, E, F>(
        &self,
        branch: &'static str,
        operation: &'static str,
        future: F,
    ) -> Result<T, E>
    where
        F: Future<Output = Result<T, E>>,
    {
        let guard = SubphaseGuard::new(
            &self.attempt_id,
            self.correlation_digest.clone(),
            branch,
            operation,
        );
        let result = future.await;
        guard.finish(startup_outcome(Some(result.is_ok())));
        // Nested observations must not reset the enclosing phase's clock.
        result
    }
}

struct SubphaseGuard {
    started: Instant,
    branch: &'static str,
    operation: &'static str,
    attempt_id: String,
    correlation_digest: Option<String>,
    finished: bool,
}

impl SubphaseGuard {
    // formal: blocked — Capture the original start time and trace fields. | Monotonic clock and string allocation | Preserve every supplied field. | nested_success_and_error_preserve_the_enclosing_clock_and_results
    fn new(
        attempt_id: &str,
        correlation_digest: Option<String>,
        branch: &'static str,
        operation: &'static str,
    ) -> Self {
        Self {
            started: Instant::now(),
            branch,
            operation,
            attempt_id: attempt_id.to_string(),
            correlation_digest,
            finished: false,
        }
    }

    // formal: no decision — Mark the guard finished and emit the supplied outcome.
    fn finish(mut self, outcome: StartupOutcome) {
        self.finished = true;
        self.emit(outcome);
    }

    // formal: blocked — Emit the original payload-free fields and literal outcome. | Monotonic clock and tracing | Preserve the exact attempt and optional correlation. | cancellation_emits_once_without_inheriting_the_callers_span
    fn emit(&self, outcome: StartupOutcome) {
        tracing::info!(
            target: "layer3_adapter::hosted::startup_timing",
            parent: None,
            phase = "protocol_session_subphase",
            branch = self.branch,
            operation = self.operation,
            elapsed_ms = self.started.elapsed().as_millis(),
            outcome = outcome.label(),
            attempt_id = %self.attempt_id,
            correlation_digest = self.correlation_digest.as_deref().unwrap_or("unknown"),
            "Conversation startup subphase completed"
        );
    }
}

#[cfg(test)]
#[path = "startup_timing_tests.rs"]
mod tests;

impl Drop for SubphaseGuard {
    // formal: core — Emit the checked cancellation outcome only while the guard is unfinished. | hosted::startup_timing_policy::startup_cancelled, hosted::startup_timing_policy::startup_outcome
    fn drop(&mut self) {
        if startup_cancelled(self.finished) {
            self.emit(startup_outcome(None));
        }
    }
}
