//! Payload-free timings for the independent stages of opening a conversation.
use sha2::{Digest as _, Sha256};
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

tokio::task_local! {
    static SUPERVISOR_OPERATION: String;
}

static STARTUP_ORDINAL: AtomicU64 = AtomicU64::new(0);

pub(super) async fn with_operation<F: Future>(identity: &str, fence: u64, open: F) -> F::Output {
    let mut hash = Sha256::new();
    hash.update(fence.to_be_bytes());
    hash.update(identity.as_bytes());
    let digest = format!("{:x}", hash.finalize());
    SUPERVISOR_OPERATION.scope(digest, open).await
}

/// Process-local correlation for an authenticated attachment. The ordinal
/// prevents a reply queued for an older socket from matching an inner RPC on
/// the new socket. The supervisor operation itself is never regenerated.
pub(super) fn attachment_id() -> String {
    attempt_id("acp-attachment")
}

pub(super) fn initialize_id(namespace: &str) -> String {
    format!("{:x}", Sha256::digest(namespace.as_bytes()))
}

fn attempt_id(purpose: &str) -> String {
    let ordinal = STARTUP_ORDINAL.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let mut digest = Sha256::new();
    digest.update(purpose.as_bytes());
    digest.update(pid.to_be_bytes());
    digest.update(ordinal.to_be_bytes());
    if let Some(authority) = crate::owner_protocol::current_authority() {
        let owner = authority.owner();
        digest.update(owner.epoch.to_be_bytes());
        digest.update((owner.instance_id.len() as u64).to_be_bytes());
        digest.update(owner.instance_id.as_bytes());
    }
    let _ = SUPERVISOR_OPERATION.try_with(|operation| digest.update(operation.as_bytes()));
    // Keep the existing 36-byte budget for the attachment's RPC namespace.
    format!("{:x}", digest.finalize())[..36].to_owned()
}

pub(super) struct StartupTiming {
    last: Instant,
    attempt_id: String,
    correlation_digest: Option<String>,
}

impl StartupTiming {
    pub(super) fn new() -> Self {
        Self::with_correlation(None)
    }

    pub(super) fn for_agent(correlation_digest: String) -> Self {
        Self::with_correlation(Some(correlation_digest))
    }

    fn with_correlation(correlation_digest: Option<String>) -> Self {
        Self {
            last: Instant::now(),
            attempt_id: attempt_id("startup-trace"),
            correlation_digest,
        }
    }

    pub(super) fn completed(&mut self, phase: &'static str) {
        let now = Instant::now();
        let elapsed_ms = now.duration_since(self.last).as_millis();
        if let Some(correlation_digest) = &self.correlation_digest {
            tracing::info!(
                parent: None,
                phase,
                elapsed_ms,
                attempt_id = %self.attempt_id,
                correlation_digest,
                "Conversation startup phase completed"
            );
        } else {
            tracing::info!(phase, elapsed_ms, "Conversation startup phase completed");
        }
        self.last = now;
    }

    pub(super) async fn subphase<T, E, F>(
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
        guard.finish(if result.is_ok() { "ok" } else { "error" });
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

    fn finish(mut self, outcome: &'static str) {
        self.finished = true;
        self.emit(outcome);
    }

    fn emit(&self, outcome: &'static str) {
        tracing::info!(
            parent: None,
            phase = "protocol_session_subphase",
            branch = self.branch,
            operation = self.operation,
            elapsed_ms = self.started.elapsed().as_millis(),
            outcome,
            attempt_id = %self.attempt_id,
            correlation_digest = self.correlation_digest.as_deref().unwrap_or("unknown"),
            "Conversation startup subphase completed"
        );
    }
}

#[cfg(test)]
#[path = "startup_timing_tests.rs"]
pub(super) mod tests;

impl Drop for SubphaseGuard {
    fn drop(&mut self) {
        if !self.finished {
            self.emit("cancelled");
        }
    }
}
