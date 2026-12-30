//! Bind the Sandbox Ops scheduler to the existing Agent title worker.
pub(super) use cma_sandbox_ops::title_scheduler::AgentTitleScheduler;
use cma_sandbox_ops::title_scheduler::TitleScheduleWork;
use layer2_core::diagnostic_context::DiagnosticContext;
use layer2_core::sandbox::store::{Page, PageRequest};
use layer2_core::sandbox::{AgentTitleOutcome, AgentTitleServiceError};
use layer2_core::AgentId;
use std::sync::Arc;

use super::title_worker::AgentTitleWorker;

#[async_trait::async_trait]
impl TitleScheduleWork for AgentTitleWorker {
    // formal: no decision — Attach the original discovery context to the candidate read
    async fn candidates(
        &self,
        page: &PageRequest,
    ) -> Result<Page<AgentId>, AgentTitleServiceError> {
        DiagnosticContext::background("title_scheduler")
            .with_phase("discovery")
            .scope(self.candidates(page))
            .await
    }

    // formal: no decision — Attach the original execution context to the title worker call
    async fn run_one(
        self: Arc<Self>,
        id: &AgentId,
    ) -> Result<AgentTitleOutcome, AgentTitleServiceError> {
        DiagnosticContext::background("title_scheduler")
            .with_phase("execution")
            .scope(AgentTitleWorker::run_one(&self, id))
            .await
    }
}
