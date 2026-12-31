//! Ephemeral diagnostic labels. Callers supply only registered operation names,
//! route templates and opaque hashes, never resource IDs or payload values.
use std::{future::Future, sync::Arc};

use crate::diagnostic_context_rules::{background_labels, scope_inputs, scoped_context};

tokio::task_local! { static CONTEXT: DiagnosticContext; }

#[derive(Clone, Debug)]
pub struct DiagnosticContext {
    pub route: Arc<str>,
    pub request_hash: Arc<str>,
    pub worker: &'static str,
    pub phase: &'static str,
}

impl Default for DiagnosticContext {
    // formal: core — Allocate two fresh strings from the checked default labels. | diagnostic_context_rules::background_labels
    fn default() -> Self {
        let labels = background_labels("unattributed");
        Self {
            route: labels.route.into(),
            request_hash: labels.request_hash.into(),
            worker: labels.worker,
            phase: labels.phase,
        }
    }
}

impl DiagnosticContext {
    // formal: blocked — Tokio task-local storage supplies the lookup to scoped_context, with a fresh fallback when the task has no context. | diagnostic_labels::current_distinguishes_active_context_from_a_fresh_default
    pub fn current() -> Self {
        scoped_context(CONTEXT.try_with(Clone::clone)).unwrap_or_default()
    }

    // formal: core — Allocate fresh strings and retain the checked worker and phase labels. | diagnostic_context_rules::background_labels
    pub fn background(worker: &'static str) -> Self {
        let labels = background_labels(worker);
        Self {
            route: labels.route.into(),
            request_hash: labels.request_hash.into(),
            worker: labels.worker,
            phase: labels.phase,
        }
    }

    // formal: no decision — Replace the worker label on the supplied context.
    pub fn with_worker(mut self, worker: &'static str) -> Self {
        self.worker = worker;
        self
    }

    // formal: no decision — Replace the phase label on the supplied context.
    pub fn with_phase(mut self, phase: &'static str) -> Self {
        self.phase = phase;
        self
    }

    // formal: core — Pass the original labels and future to Tokio task-local scope at first poll. | diagnostic_context_rules::scope_inputs
    pub async fn scope<F: Future>(self, future: F) -> F::Output {
        let (context, future) = self.scope_arguments(future);
        CONTEXT.scope(context, future).await
    }

    /// For streaming bodies whose polls occur after the request future returns.
    // formal: core — Pass cloned labels and the original callback to the Tokio task-local scope. | diagnostic_context_rules::scope_inputs
    pub fn sync_scope<T>(&self, operation: impl FnOnce() -> T) -> T {
        let (context, operation) = self.clone().scope_arguments(operation);
        CONTEXT.sync_scope(context, operation)
    }

    // formal: core — Carry both supplied shared strings and the worker and phase labels through the checked scope input projection. | diagnostic_context_rules::scope_inputs
    fn scope_arguments<Work>(self, work: Work) -> (Self, Work) {
        let ((route, request_hash, worker, phase), work) = scope_inputs(
            (self.route, self.request_hash, self.worker, self.phase),
            work,
        );
        (
            Self {
                route,
                request_hash,
                worker,
                phase,
            },
            work,
        )
    }
}
