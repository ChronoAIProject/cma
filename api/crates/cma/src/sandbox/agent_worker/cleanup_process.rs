use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, AgentCleanupDebt, AgentStatus, AgentWorkStep, Sandbox};
use layer3_adapter::AgentCloseRequest;

use super::super::startup_support::{has_startup_evidence, initial_open_request};
use super::super::support::{cleanup_failure, AgentContext, WorkerFailure};
use super::super::AgentWorker;
use super::invalid_cleanup_failure;

impl AgentWorker {
    pub(super) async fn close_initial_open_debt(
        &self,
        agent: &Agent,
        fence: u64,
        sandbox: Sandbox,
        debt: &AgentCleanupDebt,
    ) -> Result<Option<AgentCloseRequest>, WorkerFailure> {
        let context = self.context_with_parent(agent, Some(sandbox)).await?;
        let open = initial_open_request(agent, &context);
        if debt.operation_id != open.operation_id || debt.request_sha256 != open.request_sha256 {
            return Err(invalid_cleanup_failure());
        }
        // The retained intent identifies the process before a conversation
        // generation exists. The runtime must confirm Close before we settle it.
        self.close_bound_process(agent, fence, &context)
            .await
            .map(Some)
    }

    pub(super) async fn close_process_effect(
        &self,
        agent: &Agent,
        fence: u64,
        parent: Sandbox,
    ) -> Result<Option<AgentCloseRequest>, WorkerFailure> {
        let context = self.context_with_parent(agent, Some(parent)).await?;
        if no_open_process(agent) {
            return Ok(None);
        }
        self.close_bound_process(agent, fence, &context)
            .await
            .map(Some)
    }

    async fn close_bound_process(
        &self,
        agent: &Agent,
        fence: u64,
        context: &AgentContext,
    ) -> Result<AgentCloseRequest, WorkerFailure> {
        let request = agent
            .close_process_request()
            .map_err(|_| invalid_cleanup_failure())?;
        self.dependencies
            .adapter
            .close_agent(&context.runtime, fence, &request)
            .await
            .map(|()| request)
            .map_err(cleanup_failure)
    }
}

pub(super) fn no_open_process(agent: &Agent) -> bool {
    no_conversation_identity(agent) && !has_startup_evidence(agent, AgentWorkStep::OpenConversation)
}

pub(super) fn initial_open_debt(agent: &Agent) -> Option<&AgentCleanupDebt> {
    if agent.status != AgentStatus::Starting
        || !no_conversation_identity(agent)
        || agent
            .work
            .receipts
            .iter()
            .any(|receipt| receipt.step == AgentWorkStep::OpenConversation)
    {
        return None;
    }
    let mut debts = agent
        .work
        .cleanup_debt
        .iter()
        .filter(|debt| debt.step == AgentWorkStep::OpenConversation);
    let debt = debts.next()?;
    debts.next().is_none().then_some(debt)
}

fn no_conversation_identity(agent: &Agent) -> bool {
    agent.work.warm_conversation_id.is_none()
        && agent.conversation.conversation_id.is_none()
        && agent.conversation.runtime_generation.is_none()
}
