//! Bind the Sandbox suggestion worker to the existing application stores.

use std::sync::Arc;

pub(crate) use cma_sandbox_ops::suggestion_worker::SuggestionWorker;
use layer2_core::budget::RequestBudget;
#[cfg(test)]
use layer2_core::sandbox::suggestions::*;
use layer2_core::sandbox::{
    store::AgentLifecycleStore, suggestions::SuggestionStore, task_experience::TaskExperiencePolicy,
};

use super::{credential::SandboxCredentialController, title_worker::TitleRuntimeEndpoint};
use crate::store::MongoSandboxStore;

// formal: core — Bind the original Mongo store as the worker stores and request budget. | cma_sandbox_ops::suggestion_worker::SuggestionWorker::new
pub(super) fn new(
    store: Arc<MongoSandboxStore>,
    credentials: Arc<dyn SandboxCredentialController>,
    runtime: Arc<dyn TitleRuntimeEndpoint>,
    model: String,
) -> Arc<SuggestionWorker> {
    with_dependencies(
        store.clone(),
        store.clone(),
        credentials,
        runtime,
        model,
        store.writer_policy.clone(),
        Some(store),
    )
}

// formal: blocked — Bind the existing lazy endpoint and scoped credential reads. | CMA title endpoint and SandboxCredentialController async traits | cma_sandbox_ops::suggestion_worker::SuggestionWorker::new | missing_or_replaced_custody_during_reservation_refuses_dispatch
pub(super) fn with_dependencies(
    store: Arc<dyn AgentLifecycleStore>,
    suggestions: Arc<dyn SuggestionStore>,
    credentials: Arc<dyn SandboxCredentialController>,
    runtime: Arc<dyn TitleRuntimeEndpoint>,
    model: String,
    writer_policy: Arc<TaskExperiencePolicy>,
    request_budget: Option<Arc<dyn RequestBudget>>,
) -> Arc<SuggestionWorker> {
    SuggestionWorker::new(
        store,
        suggestions,
        move |id, generation| {
            let credentials = Arc::clone(&credentials);
            Box::pin(async move { credentials.material(&id, generation).await })
        },
        move |sandbox| {
            let runtime = Arc::clone(&runtime);
            Box::pin(async move { runtime.endpoint(sandbox).await })
        },
        model,
        writer_policy,
        request_budget,
    )
}

#[cfg(test)]
#[path = "suggestion_worker_tests.rs"]
mod tests;
