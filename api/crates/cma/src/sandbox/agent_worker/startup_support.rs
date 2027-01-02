use layer2_core::agent_ownership::Authority;
use layer2_core::sandbox::store::{AgentStartupClaim, AgentStartupReady, SandboxStoreError};
use layer2_core::sandbox::AgentOperationError;
use layer3_adapter::owner_protocol::TransportAuthority;
use layer3_adapter::{AdapterError, AgentOpenRequest};
use tokio::sync::mpsc;

use super::same_recovery_observation;
use super::support::runtime_options;
#[cfg(test)]
use crate::sandbox::live_agents::LiveAgentRegistry;
use crate::sandbox::live_agents::{
    InputStatus, LiveAgentRegistryError, LiveAgentTarget, RetainedInputAction, RetainedOutput,
};
use crate::store::MongoSandboxStore;

pub(super) const UPDATE_BUFFER: usize = 256;
// Leave time in the 30s reconciliation deadline for admission and publication.
const RETAINED_ATTACH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

mod recording_rules;
mod settings_rules;
use recording_rules::{
    attachment_recording, AttachmentObservation, AttachmentRecording, ContextReplayRefusal,
};
use settings_rules::retained_attachment_choice;

// formal: core — Project the stored Agent choices and retain the selected permission and confirmed settings. | settings_rules::retained_attachment_choice
pub(in crate::sandbox) fn retained_attachment_settings(
    agent: &layer2_core::sandbox::Agent,
) -> layer3_adapter::RetainedAgentSettings {
    use layer3_adapter::{ConversationInput, RetainedAgentSettings};

    let profile_permission = match agent.profile.content.permission_level {
        layer2_core::profiles::PermissionLevel::Guarded => layer3_adapter::PermissionLevel::Guarded,
        layer2_core::profiles::PermissionLevel::Autonomous => {
            layer3_adapter::PermissionLevel::Autonomous
        }
    };
    let stored = agent.conversation.settings.as_ref().map(|settings| {
        let ConversationInput::Configure {
            model,
            permission,
            reasoning_effort,
            ..
        } = settings.runtime_input()
        else {
            unreachable!("Agent settings always project to Configure");
        };
        (permission, model, reasoning_effort)
    });
    // The existing guarded replay still owns an unsettled settings write.
    let pending = stored.is_some() && agent.settings_pending();
    let (permission, confirmed) = retained_attachment_choice(profile_permission, stored, pending);
    let mut retained = RetainedAgentSettings::permission_only(permission);
    if let Some((model, effort)) = confirmed {
        retained.model = Some(model);
        retained.reasoning_effort = effort;
    }
    retained
}

pub(super) fn attachment_refusal(error: AdapterError) -> SandboxStoreError {
    match error {
        AdapterError::AtCapacity(_) | AdapterError::RuntimeCapacity(_) => {
            SandboxStoreError::SessionCapacityUnavailable
        }
        AdapterError::TransactionCleanupCapacityExhausted => {
            SandboxStoreError::TransactionCleanupCapacityExhausted
        }
        AdapterError::AccessRevoked
        | AdapterError::StaleFence { .. }
        | AdapterError::OperationIdentityConflict(_) => SandboxStoreError::Conflict,
        error => SandboxStoreError::Unavailable(error.to_string()),
    }
}

pub(super) enum AttachmentFailure {
    Store(SandboxStoreError),
    RetryAttachment(SandboxStoreError),
    PacedUntil {
        observed_at: std::time::SystemTime,
        until: u64,
    },
}

impl From<SandboxStoreError> for AttachmentFailure {
    fn from(error: SandboxStoreError) -> Self {
        Self::Store(error)
    }
}

impl From<AttachmentFailure> for SandboxStoreError {
    fn from(error: AttachmentFailure) -> Self {
        match error {
            AttachmentFailure::Store(error) | AttachmentFailure::RetryAttachment(error) => error,
            AttachmentFailure::PacedUntil { .. } => SandboxStoreError::Conflict,
        }
    }
}

// formal: no decision — Carry a closed attachment through existing retained runtime refusal pacing.
fn closed_retained_input() -> AttachmentFailure {
    AttachmentFailure::RetryAttachment(SandboxStoreError::Unavailable(
        "Retained Agent input closed before it could be used".into(),
    ))
}

// formal: no decision — Preserve an unreadable clock error and keep the original rounded-up wake.
fn retained_retry_until(
    observed_at: std::time::SystemTime,
    delay: std::time::Duration,
) -> Result<u64, SandboxStoreError> {
    use std::time::{Duration, SystemTime};

    let elapsed = observed_at
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_err(|error| {
            SandboxStoreError::Unavailable(format!("Retained Agent retry clock: {error}"))
        })?;
    Ok(elapsed
        .saturating_add(delay)
        .saturating_add(Duration::from_nanos(999_999_999))
        .as_secs())
}

#[cfg(test)]
#[test]
fn retained_retry_requires_a_readable_clock() {
    use std::time::{Duration, SystemTime};

    let epoch = SystemTime::UNIX_EPOCH;
    let delay = Duration::from_millis(900);
    assert!(matches!(
        retained_retry_until(epoch - Duration::from_millis(1), delay),
        Err(SandboxStoreError::Unavailable(_))
    ));
    assert_eq!(
        retained_retry_until(epoch + Duration::from_millis(100), delay),
        Ok(1)
    );
    assert_eq!(
        retained_retry_until(epoch + Duration::from_millis(101), delay),
        Ok(2)
    );
}

impl super::AgentWorker {
    /// Returns whether this attempt installed a recording. Recovery callers
    /// can skip a redundant wake when the exact recording was already live.
    // formal: blocked — Astra, retained runtime IO. Apply sandbox::live_agents::input_rule::retained_input_action before provider replacement and keep the existing attachment compare-and-set. | sandbox::agent_worker_tests::sdk_conformance_tests::receiver_handoff_tests::closed_input_keeps_active_output_and_reconnects_for_the_waiting_message
    pub(super) async fn attach_runtime_witness(
        &self,
        store: &MongoSandboxStore,
        authority: &Authority,
        target: &LiveAgentTarget,
        sandbox_id: &layer2_core::SandboxId,
        startup: Option<(&AgentStartupClaim, &AgentStartupReady)>,
    ) -> Result<bool, AttachmentFailure> {
        if authority.token.agent_id != target.agent_id || !authority.is_current() {
            return Err(SandboxStoreError::Conflict.into());
        }
        let registry = &self.dependencies.registry;
        // The provider replaces its previous link during Attach. Hold this
        // Agent's lock through readback and publication to preserve that order.
        let _attachment = registry.lock_verified_attachment(&target.agent_id).await;
        if startup.is_none() {
            authority
                .check()
                .await
                .map_err(|_| SandboxStoreError::Conflict)?;
        }
        let closed_before_read = registry.closed_input_recorder(target, &authority.token);
        let mut observed = store
            .read_runtime_attachment(&authority.token, startup)
            .await?
            .ok_or(SandboxStoreError::Conflict)?;
        if observed.sandbox.id != *sandbox_id
            || observed.attachment.conversation_id != target.conversation_id
            || observed.attachment.conversation_generation != target.runtime_generation
            || !authority.is_current()
        {
            return Err(SandboxStoreError::Conflict.into());
        }
        let fence = observed.attachment.authority_fence;
        let active_turn = observed.agent.conversation.active_turn;
        let mut control = None;
        let action = registry.retained_input_action(
            target,
            &authority.token,
            fence,
            closed_before_read,
            active_turn,
            None,
        );
        let reuse = match action {
            RetainedInputAction::Reuse => true,
            RetainedInputAction::Replace => false,
            RetainedInputAction::KeepRecording => {
                if startup.is_some() {
                    return Err(SandboxStoreError::Conflict.into());
                }
                control = store
                    .read_retained_control_handoff(&authority.token, &observed.agent)
                    .await?;
                let action = registry.retained_input_action(
                    target,
                    &authority.token,
                    fence,
                    closed_before_read,
                    active_turn,
                    control.as_ref().map(|control| control.turn),
                );
                match action {
                    RetainedInputAction::Reuse => true,
                    RetainedInputAction::KeepRecording => {
                        return Err(SandboxStoreError::Conflict.into())
                    }
                    RetainedInputAction::Replace => false,
                }
            }
        };
        #[cfg(test)]
        if control.is_some() {
            let pause = registry.before_control_handoff.lock().unwrap().take();
            if let Some((observed, resume)) = pause {
                let _ = observed.send(());
                let _ = resume.await;
            }
        }
        if !reuse {
            if startup.is_none() {
                if let Some(wait_ms) = registry.retained_repeat_delay_ms(
                    target,
                    &authority.token,
                    fence,
                    observed.agent.conversation.active_turn,
                ) {
                    use std::time::{Duration, SystemTime};
                    let observed_at = SystemTime::now();
                    let until = retained_retry_until(observed_at, Duration::from_millis(wait_ms))?;
                    if store
                        .waiting_message_for_connection_retry(&target.agent_id)
                        .await
                        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
                    {
                        return Err(AttachmentFailure::PacedUntil { observed_at, until });
                    }
                }
            }
            if registry
                .published_attachment(target)
                .is_some_and(|recording| recording.identity().authority_fence > fence)
            {
                return Err(SandboxStoreError::Conflict.into());
            }
            let retained_context = observed.agent.managed_context_for_replay().cloned();
            // A staged startup receiver can admit maintenance after Ready commits
            // and lose its link before attach_ready runs. Keep checking the startup
            // receipt, but recover the exact refresh as on any replacement writer.
            let recover_retained = startup.is_none()
                || retained_context.is_some()
                || observed.agent.conversation.settings.is_some();
            let (updates, mut receive) = mpsc::channel(UPDATE_BUFFER);
            let mut stream = observed.attachment.stream_id;
            let output = RetainedOutput {
                updates: &mut receive,
                stream: &mut stream,
            };
            let replay = recover_retained.then_some((output, target));
            let channel = self
                .reconnect_runtime_witness(
                    authority,
                    &observed,
                    updates,
                    replay,
                    control.as_ref().map(|control| {
                        control.native_check(store, &authority.token, &observed.agent)
                    }),
                )
                .await?;
            // The first committed receipt can pin a previously unknown stream.
            observed.attachment.stream_id = stream;
            if channel.conversation_id.as_deref() != Some(target.conversation_id.as_str()) {
                return Err(SandboxStoreError::Conflict.into());
            }
            let mut witness = store
                .read_runtime_attachment(&authority.token, startup)
                .await?
                .ok_or(SandboxStoreError::Conflict)?;
            if control.is_some() && observed.attachment.stream_id.is_none() {
                observed.attachment.stream_id = witness.attachment.stream_id;
            }
            if !authority.is_current()
                || witness.attachment != observed.attachment
                || witness.worktree != observed.worktree
                || !same_recovery_observation(&observed.agent, &witness.agent)
                || registry
                    .published_attachment(target)
                    .is_some_and(|recording| recording.identity().authority_fence > fence)
            {
                return Err(SandboxStoreError::Conflict.into());
            }
            if let Some(control) = &control {
                if control
                    .recheck(store, &authority.token, &witness.agent)
                    .await?
                    .is_none()
                {
                    return Err(SandboxStoreError::Conflict.into());
                }
            }
            // A replacement writer must settle the admitted absolute operation
            // before the new route is published to the command scheduler.
            if witness.agent.managed_context_for_replay() != retained_context.as_ref() {
                return Err(SandboxStoreError::Conflict.into());
            }
            let restored = channel.input.restored_choices();
            if retained_context.is_some() {
                let replay = Box::pin(
                    self.dependencies
                        .operations
                        .restore_pending_managed_context(&witness.agent, &channel.input),
                )
                .await;
                let replay = replay.map_err(|error| ContextReplayRefusal {
                    stale_authority: matches!(error, AgentOperationError::StaleWorkAuthority),
                    conflict: matches!(error, AgentOperationError::Conflict),
                });
                let settled =
                    match attachment_recording(AttachmentObservation::ContextReplay(replay)) {
                        AttachmentRecording::Continue(settled) => settled,
                        AttachmentRecording::Conflict => {
                            return Err(SandboxStoreError::Conflict.into());
                        }
                        AttachmentRecording::OfferUnpublished => {
                            // A refused reload remains pending. Record only a
                            // refusal from the original attach, under its old CAS.
                            store
                                .record_advisory_choice_restore(
                                    &observed, &witness, restored, false,
                                )
                                .await;
                            return Err(AttachmentFailure::RetryAttachment(
                                SandboxStoreError::Unavailable(
                                    "Retained Agent context is not confirmed".into(),
                                ),
                            ));
                        }
                        AttachmentRecording::OfferPublished | AttachmentRecording::SkipPending => {
                            unreachable!("context replay has no published attachment")
                        }
                    };
                let current = store
                    .read_runtime_attachment(&authority.token, startup)
                    .await?
                    .ok_or(SandboxStoreError::Conflict)?;
                if !authority.is_current()
                    || current.attachment != witness.attachment
                    || current.worktree != witness.worktree
                    || !same_recovery_observation(&settled, &current.agent)
                    || current.agent.conversation.operation != settled.conversation.operation
                {
                    return Err(SandboxStoreError::Conflict.into());
                }
                witness = current;
            } else if witness.agent.settings_pending() {
                Box::pin(
                    self.dependencies
                        .operations
                        .restore_pending_settings(&witness.agent, &channel.input),
                )
                .await
                .map_err(|_| {
                    AttachmentFailure::RetryAttachment(SandboxStoreError::Unavailable(
                        "Retained Agent settings are not confirmed".into(),
                    ))
                })?;
            }
            registry
                .attach_verified_runtime(
                    &witness,
                    channel.input,
                    receive,
                    self.dependencies.updates.clone(),
                    startup.is_none(),
                )
                .map_err(|error| match error {
                    LiveAgentRegistryError::NotAttached => closed_retained_input(),
                    LiveAgentRegistryError::StaleGeneration
                    | LiveAgentRegistryError::ConversationMismatch => {
                        SandboxStoreError::Conflict.into()
                    }
                })?;
            let operation = witness
                .agent
                .conversation
                .operation
                .as_ref()
                .map(|operation| (operation.intent.kind(), operation.state));
            if matches!(
                attachment_recording::<()>(AttachmentObservation::Published(operation)),
                AttachmentRecording::OfferPublished
            ) {
                // The final read supplies later application evidence. It
                // cannot replace the original attempt's observation in the CAS.
                store
                    .record_advisory_choice_restore(&observed, &witness, restored, true)
                    .await;
            }
        }
        if !authority.is_current() {
            return Err(SandboxStoreError::Conflict.into());
        }
        match registry.verified_input_status(target, &authority.token, fence) {
            InputStatus::Usable => Ok(!reuse),
            InputStatus::SenderClosed => Err(closed_retained_input()),
            _ => Err(SandboxStoreError::Conflict.into()),
        }
    }

    // formal: core — Restore saved choices only for the observed Sandbox reopen, when the receipt is unapplied and the Agent has no active turn. | sandbox::worker::lifecycle::reopen_rules::native_reopen_choices
    pub(super) async fn reconnect_runtime_witness(
        &self,
        authority: &Authority,
        observed: &crate::store::agent_runtime_attachment::RuntimeAttachmentWitness,
        updates: mpsc::Sender<layer3_adapter::ConversationUpdate>,
        replay: Option<(RetainedOutput<'_>, &LiveAgentTarget)>,
        control: Option<std::sync::Arc<layer3_adapter::hosted::RetainedControlCheck>>,
    ) -> Result<layer3_adapter::ConversationChannel, AttachmentFailure> {
        use layer3_adapter::hosted::{with_hosted_attachment_identity, HostedAttachmentIdentity};

        let receipt = &observed.attachment;
        let startup = replay.is_none();
        let offered =
            super::support::runtime_capabilities(self.dependencies.adapter.capabilities());
        offered
            .require(observed.agent.capabilities.iter())
            .map_err(|_| {
                SandboxStoreError::InvalidTransaction(
                    "startup receiver does not provide admitted capabilities",
                )
            })?;
        let runtime = if startup {
            layer3_adapter::RuntimeHandle(receipt.runtime_id.clone())
        } else {
            self.inspect_retained_runtime(observed)
                .await
                .map_err(|error| {
                    if matches!(
                        error,
                        AdapterError::Unavailable(_) | AdapterError::Rejected(_)
                    ) {
                        AttachmentFailure::RetryAttachment(attachment_refusal(error))
                    } else {
                        AttachmentFailure::Store(attachment_refusal(error))
                    }
                })?
        };
        let options = runtime_options(&observed.agent, &observed.sandbox, &observed.worktree);
        let mut retained_settings = retained_attachment_settings(&observed.agent);
        retained_settings.reopened_before_attach =
            crate::sandbox::worker::restore_choices_for_sandbox_reopen(
                &observed.sandbox,
                &receipt.rt_op_id,
                receipt.authority_fence,
                observed.retained_choice_application_revision,
                observed.agent.conversation.active_turn,
            );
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
            return Err(SandboxStoreError::Conflict.into());
        }
        let context = (!startup)
            .then(|| observed.agent.managed_context_for_replay())
            .flatten();
        let attach = with_hosted_attachment_identity(identity, async {
            if let Some(operation) = context {
                if prompt.is_some() {
                    return Err(AdapterError::Rejected(
                        "Retained context recovery requires an idle Agent".into(),
                    ));
                }
                self.dependencies
                    .adapter
                    .reconnect_agent_with_context(
                        &runtime,
                        receipt.authority_fence,
                        &request,
                        retained_settings,
                        &receipt.conversation_id,
                        operation.sequence,
                        updates,
                    )
                    .await
            } else {
                self.dependencies
                    .adapter
                    .reconnect_agent_with_prompt(
                        &runtime,
                        receipt.authority_fence,
                        &request,
                        retained_settings,
                        &receipt.conversation_id,
                        prompt,
                        updates,
                    )
                    .await
            }
        });
        let replay = replay.filter(|_| observed.agent.conversation.active_turn.is_none());
        let attach = async {
            let attach = layer3_adapter::hosted::with_retained_control_output(control, attach);
            match replay {
                Some((output, target)) => {
                    output
                        .while_opening(attach, self.dependencies.updates.as_ref(), target)
                        .await
                }
                None => attach.await,
            }
        };
        let timeout = if startup {
            self.config.open_timeout
        } else {
            self.config.open_timeout.min(RETAINED_ATTACH_TIMEOUT)
        };
        tokio::time::timeout(timeout, attach)
            .await
            .map_err(|_| {
                if startup {
                    AttachmentFailure::Store(SandboxStoreError::Unavailable(
                        "Startup conversation reattachment timed out".into(),
                    ))
                } else {
                    AttachmentFailure::RetryAttachment(SandboxStoreError::Unavailable(
                        "Retained conversation reattachment timed out".into(),
                    ))
                }
            })?
            .map_err(|error| match error {
                // A refusal belongs to this retained conversation. Preserve the
                // sweep's shared backoff for store and dependency failures.
                AdapterError::Rejected(_) => {
                    AttachmentFailure::RetryAttachment(attachment_refusal(error))
                }
                _ => attachment_refusal(error).into(),
            })
    }

    // formal: blocked — Read the bound runtime and revalidate numbered Open identity against durable Sandbox state.
    async fn inspect_retained_runtime(
        &self,
        observed: &crate::store::agent_runtime_attachment::RuntimeAttachmentWitness,
    ) -> layer3_adapter::Result<layer3_adapter::RuntimeHandle> {
        let adapter = self.dependencies.adapter.as_ref();
        let (runtime, status) = crate::sandbox::runtime_attachment::inspect_bound_runtime_after(
            adapter,
            &observed.sandbox,
            &self.config.deployment_id,
            &layer3_adapter::InspectionAdmission::claimed_agent_start(),
        )
        .await?;
        let invalid = || {
            AdapterError::OperationIdentityConflict(
                "retained attachment does not match the bound runtime".into(),
            )
        };
        if runtime.as_str() != observed.attachment.runtime_id {
            return Err(invalid());
        }
        let numbered_open = observed
            .agent
            .work
            .original_open
            .as_ref()
            .and_then(|open| {
                layer3_adapter::AgentProcessAction::Open
                    .incarnation(observed.agent.id.as_str(), &open.operation_id)
            })
            .is_some_and(|incarnation| incarnation > 1);
        if numbered_open {
            let status = match status {
                Some(status) => status,
                None => adapter.runtime_status(&runtime).await?,
            };
            status
                .ready_process_identity()
                .map_err(AdapterError::from)?;
            if !observed
                .sandbox
                .runtime_process_matches(&status)
                .map_err(|_| invalid())?
            {
                return Err(invalid());
            }
        }
        Ok(runtime)
    }
}

#[cfg(test)]
impl super::AgentWorker {
    pub(in crate::sandbox) async fn attach_memory_startup(
        &self,
        claim: &AgentStartupClaim,
        proof: &AgentStartupReady,
    ) -> Result<(), SandboxStoreError> {
        use layer3_adapter::hosted::{with_hosted_attachment_identity, HostedAttachmentIdentity};
        use layer3_adapter::{ConversationId, RuntimeHandle};

        let ready = self
            .dependencies
            .store
            .get_agent(&claim.agent.id)
            .await?
            .ok_or(SandboxStoreError::NotFound)?;
        if ready.id != proof.agent_id
            || ready.status != layer2_core::sandbox::AgentStatus::Ready
            || ready.conversation.conversation_id.as_ref() != Some(&proof.conversation_id)
            || ready.conversation.runtime_generation != Some(proof.runtime_generation)
        {
            return Err(SandboxStoreError::Conflict);
        }
        let binding = claim
            .sandbox
            .runtime
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?;
        let runtime = RuntimeHandle(binding.runtime_id.clone());
        let options = runtime_options(&ready, &claim.sandbox, &claim.worktree);
        let identity = HostedAttachmentIdentity {
            runtime: runtime.clone(),
            slot: options.slot.clone(),
            authority_fence: proof.authority_fence,
            boot_id: binding.boot_id.clone().ok_or(SandboxStoreError::Conflict)?,
            rt_op_id: proof.effect_key.clone(),
            conversation_id: ConversationId::new(proof.conversation_id.as_str()),
            stream_id: None,
        };
        let request = AgentOpenRequest::new(
            &proof.effect_key,
            options,
            Some(proof.conversation_id.clone()),
        );
        let (updates, receive) = mpsc::channel(UPDATE_BUFFER);
        let channel = with_hosted_attachment_identity(
            identity,
            self.dependencies.adapter.reconnect_agent(
                &runtime,
                proof.authority_fence,
                &request,
                retained_attachment_settings(&ready),
                &proof.conversation_id,
                updates,
            ),
        )
        .await
        .map_err(attachment_refusal)?;
        if channel.conversation_id.as_ref() != Some(&proof.conversation_id) {
            return Err(SandboxStoreError::Conflict);
        }
        let registry = &self.dependencies.registry;
        let attachment = registry
            .attach(
                ready.id,
                proof.conversation_id.clone(),
                proof.runtime_generation,
                proof.authority_fence,
                ready.capabilities,
                channel.input,
                receive,
                self.dependencies.updates.clone(),
            )
            .map_err(|_| SandboxStoreError::Conflict)?;
        if registry.publish_and_activate(&attachment).is_err() {
            registry.rollback(&attachment);
            return Err(SandboxStoreError::Conflict);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use layer2_core::agent_ownership::{
        test_support::MemoryOwnershipStore, Member, OwnershipCoordinator, PROTOCOL_VERSION,
    };
    use layer2_core::sandbox::{store::InMemorySandboxStore, DurableAgentUpdateRecorder};
    use layer2_core::{AgentId, RuntimeCapabilities};
    use layer3_adapter::ConversationInputSender;

    use super::*;

    #[tokio::test]
    async fn startup_reuses_only_the_published_fence_under_the_same_owner() {
        let registry = Arc::new(LiveAgentRegistry::default());
        let coordinator = OwnershipCoordinator::register(
            Arc::new(MemoryOwnershipStore::default()),
            Member {
                instance_id: "attachment-owner".into(),
                protocol: PROTOCOL_VERSION,
                relay_address: "http://attachment-owner.invalid".into(),
                expires_at_ms: 0,
                draining: false,
                owned_agents: 0,
                max_owned_agents: 8,
            },
        )
        .await
        .unwrap();
        registry.install_ownership(coordinator.clone());
        let target = LiveAgentTarget {
            agent_id: AgentId::generate(),
            conversation_id: "original-conversation".into(),
            runtime_generation: 3,
        };
        let owner = coordinator
            .acquire(&target.agent_id)
            .await
            .unwrap()
            .unwrap();
        let recorder = DurableAgentUpdateRecorder::new(Arc::new(InMemorySandboxStore::default()));
        let mut senders = Vec::new();
        for fence in [6, 7, 8] {
            let (sender, updates) = mpsc::channel(1);
            let attachment = owner
                .run(async {
                    registry.attach(
                        target.agent_id.clone(),
                        target.conversation_id.clone(),
                        target.runtime_generation,
                        fence,
                        RuntimeCapabilities::default(),
                        ConversationInputSender::spawn(1, |_| async { Ok(()) }),
                        updates,
                        recorder.clone(),
                    )
                })
                .await
                .unwrap()
                .unwrap();
            registry.publish_and_activate(&attachment).unwrap();
            senders.push(sender);
            assert!(registry.owned_target_is_recording(&target, &owner.token));
            assert_eq!(
                matches!(
                    registry.verified_input_status(&target, &owner.token, 7),
                    InputStatus::Usable
                ),
                fence == 7
            );
        }
    }

    #[test]
    fn attachment_keeps_capacity_custody_and_transport_failures_distinct() {
        assert_eq!(
            attachment_refusal(AdapterError::AtCapacity("stream slots in use".into())),
            SandboxStoreError::SessionCapacityUnavailable
        );
        assert_eq!(
            attachment_refusal(AdapterError::AccessRevoked),
            SandboxStoreError::Conflict
        );
        assert_eq!(
            attachment_refusal(AdapterError::StaleFence { current_fence: 8 }),
            SandboxStoreError::Conflict
        );
        assert!(matches!(
            attachment_refusal(AdapterError::Unavailable("receiver disconnected".into())),
            SandboxStoreError::Unavailable(_)
        ));
    }
}
