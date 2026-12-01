use layer2_core::sandbox::{Agent, AgentWorkStep};
use layer3_adapter::{AgentOpenRequest, AgentProcessAction, WorktreeReceipt, WorktreeRequest};

use super::support::{runtime_options, AgentContext, WorkerFailure};
use crate::sandbox::live_agents::{LiveAgentRegistryError, LiveAgentTarget};

pub(super) fn live_target(agent: &Agent) -> Result<LiveAgentTarget, WorkerFailure> {
    match (
        agent.conversation.conversation_id.as_ref(),
        agent.conversation.runtime_generation,
    ) {
        (Some(conversation_id), Some(runtime_generation))
            if !conversation_id.trim().is_empty() && runtime_generation > 0 =>
        {
            Ok(LiveAgentTarget {
                agent_id: agent.id.clone(),
                conversation_id: conversation_id.clone(),
                runtime_generation,
            })
        }
        _ => Err(WorkerFailure::terminal(
            "agent_conversation_state_invalid",
            "agent conversation identity is incomplete",
        )),
    }
}

pub(super) fn valid_conversation_id(id: Option<String>) -> Result<String, WorkerFailure> {
    id.filter(|value| !value.trim().is_empty() && value.len() <= 512)
        .ok_or_else(|| {
            WorkerFailure::terminal(
                "agent_conversation_not_ready",
                "runtime did not return a ready conversation identity",
            )
        })
}

pub(super) fn valid_worktree_receipt(
    context: &AgentContext,
    request: &WorktreeRequest,
    receipt: &WorktreeReceipt,
) -> bool {
    receipt.operation_id == request.operation_id
        && receipt.request_sha256 == request.request_sha256
        && receipt.workspace == request.workspace
        && receipt.name == request.name
        && receipt.path == context.worktree.path
        && receipt.branch == context.worktree.branch
        && receipt.base_commit == context.worktree.base_commit
}

pub(super) fn registry_failure(error: LiveAgentRegistryError) -> WorkerFailure {
    match error {
        LiveAgentRegistryError::StaleGeneration | LiveAgentRegistryError::NotAttached => {
            WorkerFailure::retryable("agent_runtime_attachment_conflict", error.to_string())
        }
        LiveAgentRegistryError::ConversationMismatch => {
            WorkerFailure::terminal("agent_conversation_identity_mismatch", error.to_string())
        }
    }
}

pub(super) fn has_startup_evidence(agent: &Agent, step: AgentWorkStep) -> bool {
    agent
        .work
        .receipts
        .iter()
        .any(|receipt| receipt.step == step)
        || agent.work.cleanup_debt.iter().any(|debt| debt.step == step)
}

pub(super) fn initial_open_request(agent: &Agent, context: &AgentContext) -> AgentOpenRequest {
    AgentOpenRequest::new(
        AgentProcessAction::Open.operation_id(agent.id.as_str(), 1),
        runtime_options(agent, &context.sandbox, &context.worktree),
        None,
    )
}

impl super::AgentWorker {
    pub(super) async fn reconnect_startup(
        &self,
        authority: &layer2_core::agent_ownership::Authority,
        observed: &layer2_core::sandbox::store::AgentStartupAttachment,
        receipt: &layer2_core::sandbox::store::AgentStartupReady,
        updates: tokio::sync::mpsc::Sender<layer3_adapter::ConversationUpdate>,
    ) -> Result<layer3_adapter::ConversationChannel, layer2_core::sandbox::store::SandboxStoreError>
    {
        use layer2_core::sandbox::store::SandboxStoreError;
        use layer3_adapter::hosted::{with_hosted_attachment_identity, HostedAttachmentIdentity};

        let boot_id = observed
            .sandbox
            .runtime
            .as_ref()
            .and_then(|binding| binding.boot_id.clone())
            .ok_or(SandboxStoreError::Conflict)?;
        let offered =
            super::support::runtime_capabilities(self.dependencies.adapter.capabilities());
        offered
            .require(observed.agent.capabilities.iter())
            .map_err(|_| {
                SandboxStoreError::InvalidTransaction(
                    "startup receiver does not provide admitted capabilities",
                )
            })?;
        let (runtime, _) = crate::sandbox::runtime_attachment::inspect_bound_runtime(
            self.dependencies.adapter.as_ref(),
            &observed.sandbox,
            &self.config.deployment_id,
        )
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        let options = runtime_options(&observed.agent, &observed.sandbox, &observed.worktree);
        let identity = HostedAttachmentIdentity {
            runtime: runtime.clone(),
            slot: options.slot.clone(),
            authority_fence: receipt.authority_fence,
            boot_id,
            rt_op_id: receipt.effect_key.clone(),
            conversation_id: layer3_adapter::ConversationId(receipt.conversation_id.clone().into()),
            stream_id: observed.stream_id,
        };
        let request = AgentOpenRequest::new(
            &receipt.effect_key,
            options,
            Some(receipt.conversation_id.clone()),
        );
        let prompt = observed.agent.conversation.active_turn.map(|turn| {
            layer3_adapter::PromptIdentity::new(
                &receipt.conversation_id,
                receipt.runtime_generation,
                turn,
            )
        });
        if !authority.is_current() {
            return Err(SandboxStoreError::Conflict);
        }
        let attach = with_hosted_attachment_identity(
            identity,
            self.dependencies.adapter.reconnect_agent_with_prompt(
                &runtime,
                receipt.authority_fence,
                &request,
                &receipt.conversation_id,
                prompt,
                updates,
            ),
        );
        tokio::time::timeout(self.config.open_timeout, attach)
            .await
            .map_err(|_| {
                SandboxStoreError::Unavailable("Startup conversation reattachment timed out".into())
            })?
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))
    }
}
