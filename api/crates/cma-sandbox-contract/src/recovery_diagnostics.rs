//! Fixed recovery observations with optional opaque correlation for a selected fixture.
use std::{
    future::Future,
    sync::atomic::{AtomicU64, Ordering},
};
use tokio::time::Instant;
use crate::file_receiver_retry_rules::receiver_retry_valid_digest;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("recovery_diagnostics_spec.rs");

tokio::task_local! { static REFUSAL_CORRELATION: String; }
static LOCAL_INSPECTION: AtomicU64 = AtomicU64::new(0);

/// Scope diagnostics to the admitted operation's diagnostic key or a request hash.
/// Read-only inspections without either key receive process-local correlation.
// formal: blocked — Retain an admitted request hash or generate a process-local correlation. | Tokio task local and atomic ordinal | Scope the inspected future exactly once; apply the existing 64-byte hexadecimal digest rule before constructing a fallback. | recovery_diagnostics::tests::recovery_scope_and_categories_keep_the_original_values
pub async fn with_refusal_diagnostics<F: Future>(request_hash: &str, inspection: F) -> F::Output {
    let correlation =
        if receiver_retry_valid_digest(request_hash.as_bytes()) {
            request_hash.to_owned()
        } else {
            let ordinal = LOCAL_INSPECTION.fetch_add(1, Ordering::Relaxed);
            format!("{:08x}{ordinal:024x}", std::process::id())
        };
    REFUSAL_CORRELATION.scope(correlation, inspection).await
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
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
    // formal: core — Pick the exact unavailable category or carry the supplied refusal. | recovery_refusal_category
    pub fn adapter(error: &crate::AdapterError, refusal: Self) -> Self {
        recovery_refusal_category(error, refusal)
    }
}

// Rule — Only the five runtime or capacity conditions replace the supplied recovery refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_refusal_category_rule(error, refusal, result)))]
pub fn recovery_refusal_category(error: &crate::AdapterError, refusal: Reason) -> Reason {
    match error {
        crate::AdapterError::RuntimeStartupHold(_)
        | crate::AdapterError::Unavailable(_)
        | crate::AdapterError::RuntimeCapacity(_)
        | crate::AdapterError::TransactionCleanupCapacityExhausted
        | crate::AdapterError::AtCapacity(_) => Reason::Unavailable,
        _ => refusal,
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
    // formal: blocked — Capture the original monotonic start and initialize a cancelled attempt. | Tokio Instant | Exact initial flags and completed observation scope. | recovery_diagnostics::tests::recovery_scope_and_categories_keep_the_original_values
    pub fn new(stage: Stage) -> Self {
        Self {
            stage,
            started: Instant::now(),
            reason: Reason::Cancelled,
            attempted: true,
            completed: false,
        }
    }

    // formal: no decision — Store the supplied pending diagnostic reason.
    pub fn pending(&mut self, reason: Reason) {
        self.reason = reason;
    }

    // formal: no decision — Store the supplied reason and record that no inspection was attempted.
    pub fn skipped(&mut self, reason: Reason) {
        self.reason = reason;
        self.attempted = false;
    }

    // formal: no decision — Store the supplied reason and mark the original observation completed.
    pub fn finish(&mut self, reason: Reason) {
        self.reason = reason;
        self.completed = true;
    }

    // formal: blocked — Report the existing fixed provider code only under the active diagnostic correlation. | Tokio task local and tracing | Sample the existing diagnostic context before evaluating the supplied fixed-code producer. | recovery_diagnostics::tests::recovery_scope_and_categories_keep_the_original_values
    pub fn provider_refusal(&self, code: impl FnOnce() -> &'static str) {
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
    // formal: core — Classify the actual Result and return the original receipt or error untouched. | recovery_result_reason
    pub fn adapter<T>(&mut self, result: crate::Result<T>, refusal: Reason) -> crate::Result<T> {
        self.finish(recovery_result_reason(&result, refusal));
        result
    }
}

impl Drop for Observation {
    // formal: blocked — Emit the original observation and elapsed time once on Drop. | Tokio Instant, task local and tracing | Use the actual stage and reason and preserve the attempted/completed counters. | recovery_diagnostics::tests::recovery_scope_and_categories_keep_the_original_values
    fn drop(&mut self) {
        let correlation = recovery_proof_correlation(self.stage)
            .then(|| REFUSAL_CORRELATION.try_with(Clone::clone).ok())
            .flatten();
        tracing::info!(parent: None,
            stage = ?self.stage, reason = ?self.reason,
            correlation = correlation.as_deref(),
            elapsed_ms = self.started.elapsed().as_millis() as u64,
            attempted = u64::from(self.attempted), completed = u64::from(self.completed),
            admitted = u64::from(recovery_admitted(self.stage, self.reason)),
            "unpublished recovery stage"
        );
    }
}

// Rule — An ordinary successful result records success; a failed result keeps its classified reason.
#[cfg_attr(verus_keep_ghost, verus_spec(reason => ensures recovery_result_reason_rule(result, refusal, reason)))]
pub fn recovery_result_reason<T>(result: &crate::Result<T>, refusal: Reason) -> Reason {
    match result {
        Ok(_) => Reason::Success,
        Err(error) => recovery_refusal_category(error, refusal),
    }
}

// Rule — Only the proof observation carries the scoped opaque correlation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == recovery_proof_correlation_rule(stage)))]
pub fn recovery_proof_correlation(stage: Stage) -> bool {
    matches!(stage, Stage::Proof)
}

// Rule — Only a successful admission-stage observation records one admission.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == recovery_admitted_rule(stage, reason)))]
pub fn recovery_admitted(stage: Stage, reason: Reason) -> bool {
    matches!(stage, Stage::Admission) && matches!(reason, Reason::Success)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AdapterError;
    use std::cell::Cell;

    #[tokio::test]
    async fn recovery_scope_and_categories_keep_the_original_values() {
        let observation = Observation::new(Stage::Proof);
        assert!(observation.attempted);
        assert!(!observation.completed);
        assert_eq!(observation.reason, Reason::Cancelled);

        let _subscriber = tracing::subscriber::set_default(
            tracing_subscriber::fmt().with_writer(std::io::sink).finish(),
        );
        let called = Cell::new(0);
        let report = || {
            called.set(called.get() + 1);
            "fixture_refusal"
        };
        let hash = "aBcD1234".repeat(8);
        observation.provider_refusal(report);
        assert_eq!(called.get(), 0);
        with_refusal_diagnostics(&hash, async {
            assert_eq!(REFUSAL_CORRELATION.with(Clone::clone), hash);
            with_refusal_diagnostics("invalid request", async {
                let generated = REFUSAL_CORRELATION.with(Clone::clone);
                assert_eq!(generated.len(), 32);
                assert!(generated.bytes().all(|byte| byte.is_ascii_hexdigit()));
                observation.provider_refusal(report);
            }).await;
            assert_eq!(REFUSAL_CORRELATION.with(Clone::clone), hash);
        }).await;
        assert_eq!(called.get(), 1);
        assert!(REFUSAL_CORRELATION.try_with(Clone::clone).is_err());

        let mut admission = Observation::new(Stage::Admission);
        let unavailable = AdapterError::Unavailable("fixture outage".into());
        assert_eq!(admission.adapter::<()>(Err(unavailable.clone()), Reason::HomeChanged), Err(unavailable));
        assert_eq!(admission.reason, Reason::Unavailable);
        assert!(admission.completed);
        assert!(!recovery_admitted(admission.stage, admission.reason));

        let refusal = AdapterError::Rejected("fixture changed".into());
        assert_eq!(admission.adapter::<()>(Err(refusal.clone()), Reason::HomeChanged), Err(refusal));
        assert_eq!(admission.reason, Reason::HomeChanged);
        assert_eq!(admission.adapter(Ok(42), Reason::HomeChanged), Ok(42));
        assert_eq!(admission.reason, Reason::Success);
        assert!(recovery_admitted(admission.stage, admission.reason));
        assert!(recovery_proof_correlation(observation.stage));
        assert!(!recovery_proof_correlation(admission.stage));
    }
}
