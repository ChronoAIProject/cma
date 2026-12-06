//! Fixed recovery observations with optional opaque correlation for a selected fixture.
use std::{
    future::Future,
    sync::atomic::{AtomicU64, Ordering},
};
use tokio::time::Instant;

tokio::task_local! { static REFUSAL_CORRELATION: String; }
static LOCAL_INSPECTION: AtomicU64 = AtomicU64::new(0);

/// Scope diagnostics to the admitted operation's diagnostic key or a request hash.
/// Read-only inspections without either key receive process-local correlation.
pub async fn with_refusal_diagnostics<F: Future>(request_hash: &str, inspection: F) -> F::Output {
    let correlation =
        if request_hash.len() == 64 && request_hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            request_hash.to_owned()
        } else {
            let ordinal = LOCAL_INSPECTION.fetch_add(1, Ordering::Relaxed);
            format!("{:08x}{ordinal:024x}", std::process::id())
        };
    REFUSAL_CORRELATION.scope(correlation, inspection).await
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Discovery,
    Opportunity,
    Snapshot,
    NativeBefore,
    NativeAfter,
    History,
    PublicationLog,
    Proof,
    Admission,
    Commit,
    ReconcileCommit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Success,
    Cancelled,
    Deadline,
    Unavailable,
    NativeChanged,
    HomeChanged,
    BootMismatch,
    RestorePending,
    MissingHistory,
    CorruptHistory,
    LedgerHeld,
    LedgerFormatUnproved,
    PublishedGeneration,
    StaleChildren,
    Ineligible,
    BindingHeld,
    IncompleteAuthority,
    UnknownCommit,
    UnresolvedCommit,
}

impl Reason {
    pub fn adapter(error: &crate::AdapterError, refusal: Self) -> Self {
        match error {
            crate::AdapterError::RuntimeStartupHold(_)
            | crate::AdapterError::Unavailable(_)
            | crate::AdapterError::RuntimeCapacity(_)
            | crate::AdapterError::TransactionCleanupCapacityExhausted
            | crate::AdapterError::AtCapacity(_) => Self::Unavailable,
            _ => refusal,
        }
    }
}

/// A completed attempt is a returned operation, not a completed lifecycle.
/// Admission is counted only at the admission stage, after its receipt returns.
pub struct Observation {
    stage: Stage,
    started: Instant,
    reason: Reason,
    attempted: bool,
    completed: bool,
}

impl Observation {
    pub fn new(stage: Stage) -> Self {
        Self {
            stage,
            started: Instant::now(),
            reason: Reason::Cancelled,
            attempted: true,
            completed: false,
        }
    }

    pub fn pending(&mut self, reason: Reason) {
        self.reason = reason;
    }

    pub fn skipped(&mut self, reason: Reason) {
        self.reason = reason;
        self.attempted = false;
    }

    pub fn finish(&mut self, reason: Reason) {
        self.reason = reason;
        self.completed = true;
    }

    pub(crate) fn provider_refusal(&self, code: impl FnOnce() -> &'static str) {
        let _ = REFUSAL_CORRELATION.try_with(|correlation| {
            tracing::info!(parent: None,
                correlation = correlation.as_str(),
                elapsed_ms = self.started.elapsed().as_millis() as u64,
                refusal_code = code(),
                "Codex recovery inspection refused"
            );
        });
    }

    /// Preserve the exact provider error while recording its bounded category.
    pub fn adapter<T>(&mut self, result: crate::Result<T>, refusal: Reason) -> crate::Result<T> {
        self.finish(match &result {
            Ok(_) => Reason::Success,
            Err(error) => Reason::adapter(error, refusal),
        });
        result
    }
}

impl Drop for Observation {
    fn drop(&mut self) {
        let correlation = (self.stage == Stage::Proof)
            .then(|| REFUSAL_CORRELATION.try_with(Clone::clone).ok())
            .flatten();
        tracing::info!(parent: None,
            stage = ?self.stage, reason = ?self.reason,
            correlation = correlation.as_deref(),
            elapsed_ms = self.started.elapsed().as_millis() as u64,
            attempted = u64::from(self.attempted), completed = u64::from(self.completed),
            admitted = u64::from(self.stage == Stage::Admission && self.reason == Reason::Success),
            "unpublished recovery stage"
        );
    }
}
