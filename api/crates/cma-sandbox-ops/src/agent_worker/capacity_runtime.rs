//! Recovery invokes only the dedicated retained-conversation adapter entry.
//! Production backends without native proof return Unsupported; no ordinary
//! reconnect, settings/context replay or PublishConnection fallback exists here.
use std::sync::Arc;

use super::capacity_request::{native_recovery_request, validate_recovery_completion};
use async_trait::async_trait;
use layer2_core::{
    sandbox::{
        agent_capacity_recovery::{
            activation::RecoveryActivation,
            ports::{CapacityRecoveryRuntime, CompletedAttachment, RecoveryError},
            state::{
                ConfirmedNativeState, RecoveryClaim, RecoveryConfirmation, RecoveryTarget,
                RecoveryWork,
            },
        },
        Agent, AgentUpdateRecorder,
    },
    AgentId, RuntimeCapabilities,
};
use layer3_adapter::{
    agent_capacity_recovery::{CapacityRecoveryError, ConfirmedAgentState},
    ConversationChannel, ConversationInputSender, ConversationUpdate, SandboxAdapter,
};
use tokio::sync::mpsc;

use super::capacity_runtime_rules::{
    recovery_activation_step, recovery_completed_step, recovery_native_state,
    recovery_provider_error, NativeRecoveryDisposition, NativeRecoveryState,
    RecoveryActivationStep, RecoveryCompletedStep,
};

pub struct RestrictedRecoveryRuntime<R> {
    adapter: Arc<dyn SandboxAdapter>,
    registry: R,
    recorder: Arc<dyn AgentUpdateRecorder>,
}

impl<R> RestrictedRecoveryRuntime<R> {
    // formal: no decision — Store the original Adapter, registry and update recorder.
    pub fn new(
        adapter: Arc<dyn SandboxAdapter>,
        registry: R,
        recorder: Arc<dyn AgentUpdateRecorder>,
    ) -> Self {
        Self {
            adapter,
            registry,
            recorder,
        }
    }
}

pub struct RetainedAttachment {
    channel: ConversationChannel,
    updates: mpsc::Receiver<ConversationUpdate>,
    work: RecoveryWork,
    authority_fence: u64,
    capabilities: RuntimeCapabilities,
}

#[async_trait]
impl<R: RecoveryRegistry> CapacityRecoveryRuntime for RestrictedRecoveryRuntime<R> {
    type Attachment = RetainedAttachment;

    // formal: blocked — Validate the original claim and confirm the native receipt against it. | RecoveryWork and Adapter future | native_recovery_request and RecoveryConfirmation::validate_for | capacity_recovery::retained_request_refuses_displaced_agent_and_fence
    async fn reattach_existing(
        &self,
        claim: &RecoveryClaim,
    ) -> Result<(Self::Attachment, RecoveryConfirmation), RecoveryError> {
        claim.work.validate()?;
        let fence = claim
            .work
            .lease
            .as_ref()
            .ok_or(RecoveryError::Conflict)?
            .fence;
        let attached = self
            .connect(&claim.work, &claim.work.target, &claim.agent, fence)
            .await?;
        attached.1.validate_for(claim)?;
        Ok(attached)
    }

    // formal: blocked — Use the exact current registry observation or the fresh restricted attachment before publication. | RecoveryActivation, process registry and Adapter future | recovery_completed_step and native_recovery_request | capacity_recovery::restricted_runtime_preserves_provider_and_activation_dispositions
    async fn reattach_completed(
        &self,
        activation: &RecoveryActivation,
    ) -> Result<CompletedAttachment<Self::Attachment>, RecoveryError> {
        let target = activation.target();
        if recovery_completed_step(self.registry.active(target, activation.writer_fence()))
            == RecoveryCompletedStep::AlreadyActive
        {
            // The service rechecks its exact receipt and current authority after
            // this observation too. No staged entry is promoted or native
            // confirmation/acknowledgement invented for an existing connection.
            return Ok(CompletedAttachment::AlreadyActivated);
        }
        let attached = self
            .connect(
                activation.completed(),
                activation.target(),
                activation.agent(),
                activation.writer_fence(),
            )
            .await?;
        activation.require_confirmation(&attached.1)?;
        Ok(CompletedAttachment::Reattached {
            attachment: attached.0,
            confirmation: Box::new(attached.1),
        })
    }

    // formal: blocked — Qualify the exact durable completion before staging and publishing this writer. | RecoveryWork, process registry and native channel | validate_recovery_completion and recovery_activation_step | capacity_recovery::restricted_runtime_rolls_back_only_a_failed_publication
    async fn acknowledge(
        &self,
        attachment: Self::Attachment,
        completed: &RecoveryWork,
    ) -> Result<(), RecoveryError> {
        validate_recovery_completion(&attachment.work, completed)?;
        let fence = attachment.authority_fence;
        let staged = self
            .registry
            .stage(RecoveryRegistryWrite {
                agent_id: completed.request.agent_id.clone(),
                conversation_id: completed.target.conversation_id.clone(),
                conversation_generation: completed.target.conversation_generation,
                fence,
                capabilities: attachment.capabilities,
                input: attachment.channel.input,
                updates: attachment.updates,
                recorder: self.recorder.clone(),
            })
            .map_err(|_| RecoveryError::Conflict)?;
        publish_recovery_stage(&self.registry, &staged)?;
        // The existing recorder ACKs each native frame only after its own exact
        // durable output receipt. No blanket output cursor is acknowledged here.
        Ok(())
    }
}

impl<R> RestrictedRecoveryRuntime<R> {
    // formal: blocked — Perform the restricted Adapter exchange and retain its exact confirmation and channel. | restricted native IO and bounded receiver | native_recovery_request, recovery_provider_error and recovery_native_state | capacity_recovery::restricted_runtime_preserves_provider_and_activation_dispositions
    async fn connect(
        &self,
        work: &RecoveryWork,
        target: &RecoveryTarget,
        agent: &Agent,
        fence: u64,
    ) -> Result<(RetainedAttachment, RecoveryConfirmation), RecoveryError> {
        let request = native_recovery_request(work, target, agent, fence)?;
        let (updates, receiver) = mpsc::channel(128);
        let connection = self
            .adapter
            .reconnect_agent_for_capacity_recovery(&request, updates)
            .await
            .map_err(provider_recovery_error)?;
        connection
            .confirmation()
            .validate_for(&request)
            .map_err(|_| RecoveryError::InvalidEvidence)?;
        let native_state = confirmed_recovery_state(&connection.confirmation().native_state);
        let confirmation = RecoveryConfirmation {
            operation_key: request.operation_key,
            target: target.clone(),
            authority_fence: request.writer_fence,
            native_state,
        };
        let (channel, _) = connection.into_parts();
        // Hold the bounded receiver here; neither the recorder nor any input
        // sender is published until the exact durable completion is established.
        Ok((
            RetainedAttachment {
                channel,
                updates: receiver,
                work: work.clone(),
                authority_fence: fence,
                capabilities: agent.capabilities.clone(),
            },
            confirmation,
        ))
    }
}

/// The existing process-local registry accepts a staged writer only after the
/// retained completion is validated by the recovery runtime.
pub trait RecoveryRegistry: Send + Sync {
    type Staged;
    type Error;

    fn active(&self, target: &RecoveryTarget, fence: u64) -> bool;
    fn stage(&self, write: RecoveryRegistryWrite) -> Result<Self::Staged, Self::Error>;
    fn publish(&self, staged: &Self::Staged) -> Result<(), Self::Error>;
    fn rollback(&self, staged: &Self::Staged);
}

pub struct RecoveryRegistryWrite {
    pub agent_id: AgentId,
    pub conversation_id: String,
    pub conversation_generation: u64,
    pub fence: u64,
    pub capabilities: RuntimeCapabilities,
    pub input: ConversationInputSender,
    pub updates: mpsc::Receiver<ConversationUpdate>,
    pub recorder: Arc<dyn AgentUpdateRecorder>,
}

// formal: blocked — Publish the exact staged writer and roll it back on a known publication failure. | process-local Registry | recovery_activation_step | capacity_recovery::restricted_runtime_rolls_back_only_a_failed_publication
pub fn publish_recovery_stage<R: RecoveryRegistry>(
    registry: &R,
    staged: &R::Staged,
) -> Result<(), RecoveryError> {
    match recovery_activation_step(registry.publish(staged)) {
        RecoveryActivationStep::Activated => Ok(()),
        RecoveryActivationStep::Rollback => {
            registry.rollback(staged);
            Err(RecoveryError::Unavailable)
        }
    }
}

// formal: blocked — Project the proved provider disposition to the current Layer 2 recovery error. | Layer 2 RecoveryError | recovery_provider_error | capacity_recovery::restricted_runtime_preserves_provider_and_activation_dispositions
pub fn provider_recovery_error(error: CapacityRecoveryError) -> RecoveryError {
    match recovery_provider_error(error) {
        NativeRecoveryDisposition::Unavailable => RecoveryError::Unavailable,
        NativeRecoveryDisposition::Conflict => RecoveryError::Conflict,
        NativeRecoveryDisposition::InvalidEvidence => RecoveryError::InvalidEvidence,
    }
}

// formal: blocked — Project the proved native state category into the current recovery receipt. | Layer 2 ConfirmedNativeState | recovery_native_state | capacity_recovery::restricted_runtime_preserves_provider_and_activation_dispositions
pub fn confirmed_recovery_state(state: &ConfirmedAgentState) -> ConfirmedNativeState {
    match recovery_native_state(state) {
        NativeRecoveryState::Idle => ConfirmedNativeState::Idle,
        NativeRecoveryState::Working => ConfirmedNativeState::Working,
        NativeRecoveryState::WaitingApproval => ConfirmedNativeState::WaitingApproval,
    }
}
