//! Content-free attribution carried only through the current request future.
//!
//! Record the first known dependency before an error is projected to a public
//! contract. Only the outer boundary reports a failed request; recovered errors,
//! successful requests and cancelled futures do not increment failure counters.
use std::{
    cell::Cell,
    future::Future,
    sync::atomic::{AtomicU64, Ordering},
};

use cma_sandbox_domain::dependency_diagnostics::{
    counter_index, keep_first, reported_failure, Failure as RetainedFailure, COUNTERS,
};
pub use cma_sandbox_domain::dependency_diagnostics::{Dependency, Operation, Reason};

pub mod response_integrity;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Failure {
    pub dependency: Dependency,
    pub reason: Reason,
}

impl Failure {
    // formal: no decision — Keep the dependency and the reason.
    pub const fn new(dependency: Dependency, reason: Reason) -> Self {
        Self { dependency, reason }
    }

    /// A bounded diagnostic only; never change the error or request's outcome.
    // formal: core — Keep the first failure of the running request. | cma_sandbox_domain::dependency_diagnostics::keep_first
    pub fn record(self) {
        let _ = CURRENT.try_with(|current| {
            current.set(Some(keep_first(current.get(), self)));
        });
    }
}

tokio::task_local! {
    static CURRENT: Cell<Option<Failure>>;
}

// formal: no decision — Run the request with an empty record and return what it holds at the end.
pub async fn capture<F: Future>(future: F) -> (F::Output, Option<Failure>) {
    CURRENT
        .scope(Cell::new(None), async {
            let result = future.await;
            (result, CURRENT.with(Cell::get))
        })
        .await
}

static FAILURES: [AtomicU64; COUNTERS] = [const { AtomicU64::new(0) }; COUNTERS];

/// API metrics use structured logs, like the existing Mongo/ledger counters.
/// Categories are finite and process-local; no dynamic label or inherited span.
// formal: core — Count the recorded failure, or an unknown local one. | cma_sandbox_domain::dependency_diagnostics::reported_failure
pub fn report(operation: Operation, failure: Option<Failure>) {
    let retained = failure.map(|failure| RetainedFailure::new(failure.dependency, failure.reason));
    let failure = reported_failure(retained);
    count(operation, Failure::new(failure.dependency, failure.reason));
}

// formal: core — Count the failure at its own place. | cma_sandbox_domain::dependency_diagnostics::counter_index
fn count(operation: Operation, failure: Failure) {
    let index = counter_index(operation, RetainedFailure::new(failure.dependency, failure.reason));
    emit(&FAILURES[index], operation, failure);
}

// formal: no decision — Count one more failure, up to the largest number, and log its three labels.
fn emit(counter: &AtomicU64, operation: Operation, failure: Failure) {
    let previous = counter
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
            Some(value.saturating_add(1))
        })
        .unwrap_or_else(|value| value);
    tracing::warn!(target: "layer2_core::dependency_diagnostics", parent: None,
        metric = "cma_dependency_failures_total",
        operation = operation.label(), dependency = failure.dependency.label(),
        reason = failure.reason.label(), count = 1u64, failures_total = previous.saturating_add(1),
        "request dependency unavailable"
    );
}

#[cfg(test)]
mod tests;
