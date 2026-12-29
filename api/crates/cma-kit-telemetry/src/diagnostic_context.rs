//! Task-local diagnostic labels for requests and background work.
//!
//! Callers supply registered names, route templates and opaque correlation text.
use std::{future::Future, sync::Arc};

mod labels;
#[cfg(not(verus_keep_ghost))]
use labels::{default_labels, request_labels, scoped_context};

tokio::task_local! { static CONTEXT: DiagnosticContext; }

#[derive(Clone, Debug)]
pub struct DiagnosticContext {
    pub route: Arc<str>,
    pub request_hash: Arc<str>,
    pub worker: &'static str,
    pub phase: &'static str,
}

impl Default for DiagnosticContext {
    // formal: core — Build an unattributed context from the fixed default labels. | diagnostic_context::labels::default_labels
    fn default() -> Self {
        let (route, request_hash, worker, phase) = default_labels();
        Self {
            route: route.into(),
            request_hash: request_hash.into(),
            worker,
            phase,
        }
    }
}

impl DiagnosticContext {
    // formal: core — Read the task-local value or use the default outside a scope. | diagnostic_context::labels::scoped_context
    pub fn current() -> Self {
        scoped_context(CONTEXT.try_with(Clone::clone)).unwrap_or_else(Self::default)
    }

    // formal: core — Use the default labels and attach the caller's background worker. | diagnostic_context::labels::default_labels
    pub fn background(worker: &'static str) -> Self {
        let (route, request_hash, _, phase) = default_labels();
        Self {
            route: route.into(),
            request_hash: request_hash.into(),
            worker,
            phase,
        }
    }

    /// Format the HTTP method and matched route template for request diagnostics.
    // formal: core — Bind the exact request labels and forward the opaque correlation text. | diagnostic_context::labels::request_labels
    pub fn request(method: &str, route: Option<&str>, request_hash: Arc<str>) -> Self {
        let (method, route, worker, phase) = request_labels(method, route);
        Self {
            route: format!("{method} {route}").into(),
            request_hash,
            worker,
            phase,
        }
    }

    // formal: no decision — Replace the worker label with the supplied value.
    pub fn with_worker(mut self, worker: &'static str) -> Self {
        self.worker = worker;
        self
    }

    // formal: no decision — Replace the phase label with the supplied value.
    pub fn with_phase(mut self, phase: &'static str) -> Self {
        self.phase = phase;
        self
    }

    // formal: blocked — Restore the outer context after asynchronous scope exit. | task-local effect | Tokio owns installation, polling and restoration. | diagnostic_context::cancellation_and_background_scopes_restore_the_outer_context
    pub async fn scope<F: Future>(self, future: F) -> F::Output {
        CONTEXT.scope(self, future).await
    }

    /// For streaming bodies whose polls occur after the request future returns.
    // formal: blocked — Restore the outer context after synchronous scope exit. | task-local effect | Tokio owns installation and restoration. | diagnostic_context::request_and_background_labels_are_exact
    pub fn sync_scope<T>(&self, operation: impl FnOnce() -> T) -> T {
        CONTEXT.sync_scope(self.clone(), operation)
    }
}

#[cfg(verus_keep_ghost)]
include!("diagnostic_context_spec.rs");
