//! Recovery invokes only the dedicated retained-conversation adapter entry.
//! Production backends without native proof return Unsupported; no ordinary
//! reconnect, settings/context replay or PublishConnection fallback exists here.
use std::sync::Arc;

use async_trait::async_trait;
use layer2_core::{
    agent_ownership::{execution_authority, OwnershipToken},
    sandbox::{
        agent_capacity_recovery::{
            activation::RecoveryActivation,
            ports::{CapacityRecoveryRuntime, CompletedAttachment, RecoveryError},
            state::{
                ConfirmedNativeState, RecoveryClaim, RecoveryConfirmation, RecoveryPhase,
                RecoveryTarget, RecoveryWork,
            },
        },
        Agent, AgentUpdateRecorder,
    },
    RuntimeCapabilities,
};
use layer3_adapter::{
    agent_capacity_recovery::{
        CapacityRecoveryError, CapacityRecoveryRequest, ConfirmedAgentState, RetainedAgentTarget,
    },
    ConversationChannel, ConversationUpdate, RuntimeHandle, SandboxAdapter,
};
use tokio::sync::mpsc;

use crate::sandbox::live_agents::{LiveAgentRegistry, LiveAgentTarget, RetainedInputAction};
use crate::store::agent_runtime_attachment::RetainedControlHandoff;
use crate::store::MongoSandboxStore;

pub(crate) struct RestrictedRecoveryRuntime {
    store: MongoSandboxStore,
    adapter: Arc<dyn SandboxAdapter>,
    registry: Arc<LiveAgentRegistry>,
    recorder: Arc<dyn AgentUpdateRecorder>,
}

impl RestrictedRecoveryRuntime {
    pub(crate) fn new(
        store: MongoSandboxStore,
        adapter: Arc<dyn SandboxAdapter>,
        registry: Arc<LiveAgentRegistry>,
        recorder: Arc<dyn AgentUpdateRecorder>,
    ) -> Self {
        Self {
            store,
            adapter,
            registry,
            recorder,
        }
    }
}

struct CapacityControlHandoff {
    owner: OwnershipToken,
    agent: Agent,
    control: RetainedControlHandoff,
}

pub(crate) struct RetainedAttachment {
    control: Option<CapacityControlHandoff>,
    _attachment_lock: tokio::sync::OwnedMutexGuard<()>,
    channel: ConversationChannel,
    updates: mpsc::Receiver<ConversationUpdate>,
    work: RecoveryWork,
    authority_fence: u64,
    capabilities: RuntimeCapabilities,
}

#[async_trait]
impl CapacityRecoveryRuntime for RestrictedRecoveryRuntime {
    type Attachment = RetainedAttachment;

    // formal: blocked — Astra, native capacity recovery. Serialize the original claimed attachment through its durable confirmation and publish. | sandbox::live_agents::capacity::tests::closed_input_is_not_usable_while_the_recorder_lives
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
        let attachment_lock = self
            .registry
            .lock_verified_attachment(&claim.agent.id)
            .await;
        let attached = self
            .connect(
                &claim.work,
                &claim.work.target,
                &claim.agent,
                fence,
                attachment_lock,
                None,
            )
            .await?;
        attached.1.validate_for(claim)?;
        Ok(attached)
    }

    // formal: blocked — Astra, native confirmation. Keep the Agent attachment lock through receipt readback and publish only the native proof for the current target. | sandbox::live_agents::capacity::tests::closed_input_is_not_usable_while_the_recorder_lives
    async fn reattach_completed(
        &self,
        activation: &RecoveryActivation,
    ) -> Result<CompletedAttachment<Self::Attachment>, RecoveryError> {
        let target = activation.target();
        let live = LiveAgentTarget {
            agent_id: target.agent_id.clone(),
            conversation_id: target.conversation_id.clone(),
            runtime_generation: target.conversation_generation,
        };
        let attachment_lock = self.registry.lock_verified_attachment(&live.agent_id).await;
        let action = self.registry.capacity_input_action(
            &live,
            activation.writer_fence(),
            target.active_turn,
            None,
        );
        let control = match action {
            RetainedInputAction::Reuse => return Ok(CompletedAttachment::AlreadyActivated),
            RetainedInputAction::Replace => None,
            RetainedInputAction::KeepRecording => {
                let owner = execution_authority().ok_or(RecoveryError::Conflict)?;
                let control = self
                    .store
                    .read_retained_control_handoff(&owner.token, activation.agent())
                    .await
                    .map_err(|_| RecoveryError::Unavailable)?
                    .ok_or(RecoveryError::Conflict)?;
                match self.registry.capacity_input_action(
                    &live,
                    activation.writer_fence(),
                    target.active_turn,
                    Some(control.turn),
                ) {
                    RetainedInputAction::Reuse => return Ok(CompletedAttachment::AlreadyActivated),
                    RetainedInputAction::KeepRecording => return Err(RecoveryError::Conflict),
                    RetainedInputAction::Replace => Some(CapacityControlHandoff {
                        owner: owner.token.clone(),
                        agent: activation.agent().clone(),
                        control,
                    }),
                }
            }
        };
        let attached = self
            .connect(
                activation.completed(),
                activation.target(),
                activation.agent(),
                activation.writer_fence(),
                attachment_lock,
                control,
            )
            .await?;
        activation.require_confirmation(&attached.1)?;
        Ok(CompletedAttachment::Reattached {
            attachment: attached.0,
            confirmation: Box::new(attached.1),
        })
    }

    // formal: blocked — Astra, current capacity publication. Allow only same-authority output progress for a verified control. | sandbox::agent_worker_tests::sdk_conformance_tests::receiver_handoff_tests::closed_input_rejoins_the_active_turn_for_its_queued_control
    fn same_completed_activation(
        &self,
        attachment: &Self::Attachment,
        original: &RecoveryActivation,
        current: &RecoveryActivation,
    ) -> bool {
        original == current
            || (attachment.control.is_some() && same_capacity_control_activation(original, current))
    }

    async fn acknowledge(
        &self,
        attachment: Self::Attachment,
        completed: &RecoveryWork,
    ) -> Result<(), RecoveryError> {
        completed.validate()?;
        let mut expected = attachment.work.clone();
        let fence = attachment.authority_fence;
        if expected.phase == RecoveryPhase::Attaching {
            expected.phase = RecoveryPhase::Completed;
            expected.revision = expected
                .revision
                .checked_add(1)
                .ok_or(RecoveryError::InvalidEvidence)?;
            expected.lease = None;
            expected.completed_at = completed.completed_at.clone();
        }
        if completed != &expected {
            return Err(RecoveryError::InvalidEvidence);
        }
        if let Some(handoff) = &attachment.control {
            if handoff
                .control
                .recheck(&self.store, &handoff.owner, &handoff.agent)
                .await
                .map_err(|_| RecoveryError::Unavailable)?
                .is_none()
            {
                return Err(RecoveryError::Conflict);
            }
        }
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

// formal: blocked — Astra, completed-capacity coordinates. Preserve the immutable receipt, target and writer before accepting verified output progress. | store::sandbox_mongo_integration_tests::agent_capacity_recovery_tests::restart::later::capacity_completed_control_allows_output_progress_during_attach
pub(crate) fn same_capacity_control_activation(
    original: &RecoveryActivation,
    current: &RecoveryActivation,
) -> bool {
    original.completed() == current.completed()
        && original.target() == current.target()
        && original.writer_fence() == current.writer_fence()
        && same_control_activation_agent(original.agent(), current.agent())
}

// formal: blocked — Astra, full durable Agent comparison. Permit only monotonic output position and its row metadata; compare all other fields. | sandbox::agent_worker_tests::sdk_conformance_tests::receiver_handoff_tests::closed_input_rejoins_the_active_turn_for_its_queued_control
pub(in crate::sandbox) fn same_control_activation_agent(original: &Agent, current: &Agent) -> bool {
    let mut normalized = current.clone();
    normalized.revision = original.revision;
    normalized.conversation.last_seq = original.conversation.last_seq;
    normalized.updated_at.clone_from(&original.updated_at);
    crate::sandbox::live_agents::retained_activation_progress(
        original.revision,
        current.revision,
        original.conversation.last_seq,
        current.conversation.last_seq,
        normalized == *original,
    )
}

impl RestrictedRecoveryRuntime {
    // formal: blocked — Astra, native capacity exchange. Carry the attachment lock across the checked exchange and subsequent publication. | sandbox::live_agents::capacity::tests::closed_input_is_not_usable_while_the_recorder_lives
    async fn connect(
        &self,
        work: &RecoveryWork,
        target: &RecoveryTarget,
        agent: &Agent,
        fence: u64,
        attachment_lock: tokio::sync::OwnedMutexGuard<()>,
        control: Option<CapacityControlHandoff>,
    ) -> Result<(RetainedAttachment, RecoveryConfirmation), RecoveryError> {
        let request = native_request(work, target, agent, fence)?;
        let (updates, receiver) = mpsc::channel(128);
        let checkpoint = control.as_ref().map(|handoff| {
            handoff
                .control
                .native_check(&self.store, &handoff.owner, &handoff.agent)
        });
        let connection = layer3_adapter::hosted::with_retained_control_output(
            checkpoint,
            self.adapter
                .reconnect_agent_for_capacity_recovery(&request, updates),
        )
        .await
        .map_err(|error| match error {
            CapacityRecoveryError::Unsupported | CapacityRecoveryError::Unavailable => {
                RecoveryError::Unavailable
            }
            CapacityRecoveryError::IdentityConflict => RecoveryError::Conflict,
            CapacityRecoveryError::StateUnconfirmed | CapacityRecoveryError::OutputUnconfirmed => {
                RecoveryError::InvalidEvidence
            }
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
                control,
                _attachment_lock: attachment_lock,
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

fn native_request(
    work: &RecoveryWork,
    target: &RecoveryTarget,
    agent: &Agent,
    fence: u64,
) -> Result<CapacityRecoveryRequest, RecoveryError> {
    work.validate()?;
    if agent.id != target.agent_id
        || agent.creation_key != target.creation_key
        || agent.creation_fingerprint != target.creation_fingerprint
        || agent.conversation.conversation_id.as_ref() != Some(&target.conversation_id)
        || agent.conversation.runtime_generation != Some(target.conversation_generation)
        || agent.conversation.active_turn != target.active_turn
        || agent.work.next_fence < work.next_fence
        || fence.checked_add(1) != Some(agent.work.next_fence)
    {
        return Err(RecoveryError::Conflict);
    }
    let request = CapacityRecoveryRequest {
        operation_key: work.request.key()?,
        writer_fence: fence,
        challenge: uuid::Uuid::new_v4().simple().to_string(),
        target: RetainedAgentTarget {
            sandbox_id: agent.sandbox_id.to_string(),
            agent_id: target.agent_id.to_string(),
            runtime: RuntimeHandle::new(&target.runtime.runtime_id),
            boot_id: target
                .runtime
                .boot_id
                .clone()
                .ok_or(RecoveryError::InvalidEvidence)?,
            provision_generation: target
                .runtime
                .provision_generation
                .ok_or(RecoveryError::InvalidEvidence)?,
            home_identity: target.home_identity.clone(),
            conversation_id: target.conversation_id.clone(),
            conversation_generation: target.conversation_generation,
            original_open_operation: target.original_open.operation_id.clone(),
            original_open_sha256: target.original_open.request_sha256.clone(),
            active_turn: target.active_turn,
        },
    };
    request
        .validate()
        .map_err(|_| RecoveryError::InvalidEvidence)?;
    Ok(request)
}
