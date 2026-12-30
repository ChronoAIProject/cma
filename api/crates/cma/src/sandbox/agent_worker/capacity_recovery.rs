//! Recovery invokes only the dedicated retained-conversation adapter entry.
//! Production backends without native proof return Unsupported; no ordinary
//! reconnect, settings/context replay or PublishConnection fallback exists here.
use std::sync::Arc;

use async_trait::async_trait;
use cma_sandbox_ops::agent_worker::capacity_request::{
    native_recovery_request, validate_recovery_completion,
};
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
    RuntimeCapabilities,
};
use layer3_adapter::{
    agent_capacity_recovery::{CapacityRecoveryError, ConfirmedAgentState},
    ConversationChannel, ConversationUpdate, SandboxAdapter,
};
use tokio::sync::mpsc;

use crate::sandbox::live_agents::{LiveAgentRegistry, LiveAgentTarget};

pub(crate) struct RestrictedRecoveryRuntime {
    adapter: Arc<dyn SandboxAdapter>,
    registry: Arc<LiveAgentRegistry>,
    recorder: Arc<dyn AgentUpdateRecorder>,
}

impl RestrictedRecoveryRuntime {
    pub(crate) fn new(
        adapter: Arc<dyn SandboxAdapter>,
        registry: Arc<LiveAgentRegistry>,
        recorder: Arc<dyn AgentUpdateRecorder>,
    ) -> Self {
        Self {
            adapter,
            registry,
            recorder,
        }
    }
}

pub(crate) struct RetainedAttachment {
    channel: ConversationChannel,
    updates: mpsc::Receiver<ConversationUpdate>,
    work: RecoveryWork,
    authority_fence: u64,
    capabilities: RuntimeCapabilities,
}

#[async_trait]
impl CapacityRecoveryRuntime for RestrictedRecoveryRuntime {
    type Attachment = RetainedAttachment;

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

    async fn reattach_completed(
        &self,
        activation: &RecoveryActivation,
    ) -> Result<CompletedAttachment<Self::Attachment>, RecoveryError> {
        let target = activation.target();
        if self.registry.recovery_attachment_is_active(
            &LiveAgentTarget {
                agent_id: target.agent_id.clone(),
                conversation_id: target.conversation_id.clone(),
                runtime_generation: target.conversation_generation,
            },
            activation.writer_fence(),
        ) {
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

    async fn acknowledge(
        &self,
        attachment: Self::Attachment,
        completed: &RecoveryWork,
    ) -> Result<(), RecoveryError> {
        validate_recovery_completion(&attachment.work, completed)?;
        let fence = attachment.authority_fence;
        let staged = self
            .registry
            .attach(
                completed.request.agent_id.clone(),
                completed.target.conversation_id.clone(),
                completed.target.conversation_generation,
                fence,
                attachment.capabilities,
                attachment.channel.input,
                attachment.updates,
                self.recorder.clone(),
            )
            .map_err(|_| RecoveryError::Conflict)?;
        if self.registry.publish_and_activate(&staged).is_err() {
            self.registry.rollback(&staged);
            return Err(RecoveryError::Unavailable);
        }
        // The existing recorder ACKs each native frame only after its own exact
        // durable output receipt. No blanket output cursor is acknowledged here.
        Ok(())
    }
}

impl RestrictedRecoveryRuntime {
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
            .map_err(|error| match error {
                CapacityRecoveryError::Unsupported | CapacityRecoveryError::Unavailable => {
                    RecoveryError::Unavailable
                }
                CapacityRecoveryError::IdentityConflict => RecoveryError::Conflict,
                CapacityRecoveryError::StateUnconfirmed
                | CapacityRecoveryError::OutputUnconfirmed => RecoveryError::InvalidEvidence,
            })?;
        connection
            .confirmation()
            .validate_for(&request)
            .map_err(|_| RecoveryError::InvalidEvidence)?;
        let native_state = match &connection.confirmation().native_state {
            ConfirmedAgentState::Idle => ConfirmedNativeState::Idle,
            ConfirmedAgentState::Working { .. } => ConfirmedNativeState::Working,
            ConfirmedAgentState::WaitingApproval { .. } => ConfirmedNativeState::WaitingApproval,
        };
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
