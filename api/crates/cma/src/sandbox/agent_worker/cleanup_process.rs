use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, AgentCleanupDebt, AgentStatus, AgentWorkStep, Sandbox};
use layer3_adapter::AgentCloseRequest;

use super::super::startup_support::{has_startup_evidence, initial_open_request};
use super::super::support::{cleanup_failure, receiver_close_failure, AgentContext, WorkerFailure};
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
        self.close_bound_process(agent, fence, &context, false)
            .await
            .map(Some)
    }

    pub(super) async fn close_process_effect(
        &self,
        agent: &Agent,
        fence: u64,
        parent: Option<Sandbox>,
        report_legacy: bool,
    ) -> Result<Option<AgentCloseRequest>, WorkerFailure> {
        let context = self.context_with_parent(agent, parent).await?;
        if no_open_process(agent) {
            return Ok(None);
        }
        self.close_bound_process(agent, fence, &context, report_legacy)
            .await
            .map(Some)
    }

    async fn close_bound_process(
        &self,
        agent: &Agent,
        fence: u64,
        context: &AgentContext,
        report_legacy: bool,
    ) -> Result<AgentCloseRequest, WorkerFailure> {
        let request = agent
            .close_process_request()
            .map_err(|_| invalid_cleanup_failure())?;
        let close = self
            .dependencies
            .adapter
            .close_agent(&context.runtime, fence, &request);
        let retiring =
            crate::sandbox::native_retirement_finalizer::NativeRetirementFinalizer::applies(
                &context.sandbox,
            );
        if !report_legacy && !retiring {
            return close.await.map(|()| request).map_err(cleanup_failure);
        }
        let (closed, observed) = layer3_adapter::receiver_failure::observe(close).await;
        let failed_receiver = retiring && observed.is_some();
        let receiver = observed
            .filter(|_| report_legacy)
            .and_then(|observed| observed.into_receiver());
        if let (Some(store), Some(receiver), Some(binding)) = (
            &self.config.retirement_reporter,
            receiver,
            &context.sandbox.runtime,
        ) {
            if receiver.owner.agent_id == agent.id.as_str()
                && context.sandbox.status == layer2_core::sandbox::SandboxStatus::Retiring
                && context.sandbox.work.step == layer2_core::sandbox::SandboxWorkStep::StopAgents
            {
                let observation = crate::store::native_retirement_action::RetirementObservation {
                    owner: context.sandbox.owner.clone(),
                    binding: binding.clone(),
                    receiver,
                };
                if let Err(error) = store.note(&context.sandbox, &observation).await {
                    tracing::debug!(sandbox_id = %context.sandbox.id,
                        retryable = matches!(error, SandboxStoreError::Unavailable(_)),
                        "retirement receiver observation was not recorded");
                }
            }
        }
        closed.map(|()| request).map_err(|error| {
            let observed_unavailable =
                failed_receiver && matches!(error, layer3_adapter::AdapterError::Unavailable(_));
            let failure = cleanup_failure(error);
            if observed_unavailable {
                receiver_close_failure(failure)
            } else {
                failure
            }
        })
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
