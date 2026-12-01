use layer2_core::agent_ownership::Authority;
use layer2_core::sandbox::store::{AgentStartupClaim, AgentStartupReady, SandboxStoreError};
use layer2_core::sandbox::{Agent, AgentWorkStep};
use layer3_adapter::owner_protocol::TransportAuthority;
use layer3_adapter::{AgentOpenRequest, AgentProcessAction, WorktreeReceipt, WorktreeRequest};
use tokio::sync::mpsc;

use super::support::{runtime_options, AgentContext, WorkerFailure};
use crate::sandbox::live_agents::{LiveAgentRegistryError, LiveAgentTarget};
use crate::store::MongoSandboxStore;

pub(super) const UPDATE_BUFFER: usize = 256;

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
    pub(super) async fn attach_runtime_witness(
        &self,
        store: &MongoSandboxStore,
        authority: &Authority,
        target: &LiveAgentTarget,
        sandbox_id: &layer2_core::SandboxId,
        startup: Option<(&AgentStartupClaim, &AgentStartupReady)>,
    ) -> Result<(), SandboxStoreError> {
        if authority.token.agent_id != target.agent_id || !authority.is_current() {
            return Err(SandboxStoreError::Conflict);
        }
        authority
            .check()
            .await
            .map_err(|_| SandboxStoreError::Conflict)?;
        let observed = store
            .read_runtime_attachment(&authority.token, startup)
            .await?
            .ok_or(SandboxStoreError::Conflict)?;
        if observed.sandbox.id != *sandbox_id
            || observed.attachment.conversation_id != target.conversation_id
            || observed.attachment.conversation_generation != target.runtime_generation
            || !authority.is_current()
        {
            return Err(SandboxStoreError::Conflict);
        }
        let registry = &self.dependencies.registry;
        if !registry.owned_target_is_recording(target, &authority.token) {
            let (updates, receive) = mpsc::channel(UPDATE_BUFFER);
            let channel = self
                .reconnect_runtime_witness(authority, &observed, updates)
                .await?;
            if channel.conversation_id.as_deref() != Some(target.conversation_id.as_str()) {
                return Err(SandboxStoreError::Conflict);
            }
            let current = store
                .read_runtime_attachment(&authority.token, startup)
                .await?
                .ok_or(SandboxStoreError::Conflict)?;
            if !authority.is_current()
                || current.attachment != observed.attachment
                || current.agent.created_at != observed.agent.created_at
                || current.worktree != observed.worktree
                || current.agent.conversation.active_turn != observed.agent.conversation.active_turn
                || current.agent.conversation.settings != observed.agent.conversation.settings
            {
                return Err(SandboxStoreError::Conflict);
            }
            let attachment = registry
                .attach(
                    target.agent_id.clone(),
                    target.conversation_id.clone(),
                    target.runtime_generation,
                    current.attachment.authority_fence,
                    current.agent.capabilities,
                    channel.input,
                    receive,
                    self.dependencies.updates.clone(),
                )
                .map_err(|_| SandboxStoreError::Conflict)?;
            if registry.publish_and_activate(&attachment).is_err() {
                registry.rollback(&attachment);
                return Err(SandboxStoreError::Conflict);
            }
        }
        if !authority.is_current() || !registry.owned_target_is_recording(target, &authority.token)
        {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(())
    }

    pub(super) async fn reconnect_runtime_witness(
        &self,
        authority: &Authority,
        observed: &crate::store::agent_runtime_attachment::RuntimeAttachmentWitness,
        updates: mpsc::Sender<layer3_adapter::ConversationUpdate>,
    ) -> Result<layer3_adapter::ConversationChannel, SandboxStoreError> {
        use layer3_adapter::hosted::{with_hosted_attachment_identity, HostedAttachmentIdentity};

        let receipt = &observed.attachment;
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
        if runtime.as_str() != receipt.runtime_id {
            return Err(SandboxStoreError::Conflict);
        }
        let options = runtime_options(&observed.agent, &observed.sandbox, &observed.worktree);
        let identity = HostedAttachmentIdentity {
            runtime: runtime.clone(),
            slot: options.slot.clone(),
            authority_fence: receipt.authority_fence,
            boot_id: receipt.boot_id.clone(),
            rt_op_id: receipt.rt_op_id.clone(),
            conversation_id: layer3_adapter::ConversationId::new(receipt.conversation_id.as_str()),
            stream_id: receipt.stream_id,
        };
        let request = AgentOpenRequest::new(
            &receipt.rt_op_id,
            options,
            Some(receipt.conversation_id.clone()),
        );
        let prompt = observed.agent.conversation.active_turn.map(|turn| {
            layer3_adapter::PromptIdentity::new(
                &receipt.conversation_id,
                receipt.conversation_generation,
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
