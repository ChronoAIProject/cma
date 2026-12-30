//! Ephemeral diagnostic labels. Callers supply only registered operation names,
//! route templates and opaque hashes, never resource IDs or payload values.
use std::{future::Future, sync::Arc};

use crate::diagnostic_context_rules::scoped_context;

tokio::task_local! { static CONTEXT: DiagnosticContext; }

#[derive(Clone, Debug)]
pub struct DiagnosticContext {
    pub route: Arc<str>,
    pub request_hash: Arc<str>,
    pub worker: &'static str,
    pub phase: &'static str,
}

impl Default for DiagnosticContext {
    // formal: no decision — Construct fresh labels with the diagnostic defaults.
    fn default() -> Self {
        Self {
            route: "none".into(),
            request_hash: "none".into(),
            worker: "unattributed",
            phase: "unspecified",
        }
    }
}

impl DiagnosticContext {
    // formal: blocked — Tokio task-local storage supplies the lookup to scoped_context, with a fresh fallback when the task has no context. | current_distinguishes_active_context_from_a_fresh_default
    pub fn current() -> Self {
        scoped_context(CONTEXT.try_with(Clone::clone)).unwrap_or_default()
    }

    // formal: no decision — Supply the named worker and the default labels.
    pub fn background(worker: &'static str) -> Self {
        Self {
            worker,
            ..Self::default()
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

    // formal: no decision — Run the supplied future in the supplied Tokio task-local context.
    pub async fn scope<F: Future>(self, future: F) -> F::Output {
        CONTEXT.scope(self, future).await
    }

    /// For streaming bodies whose polls occur after the request future returns.
    // formal: no decision — Run the supplied callback in a clone of this context.
    pub fn sync_scope<T>(&self, operation: impl FnOnce() -> T) -> T {
        CONTEXT.sync_scope(self.clone(), operation)
    }
}
