use super::input_rule::{retained_repeat_open, InputOwner, InputRequest};
use super::*;
use crate::store::agent_runtime_attachment::RuntimeAttachmentWitness;
use cma_operation_runner::{
    fenced_timeout::start_agent_publication::{
        registry_verified_placement, RegistryVerifiedPlacement,
    },
    fenced_timeout::start_agent_registry::{
        registry_recording_action, registry_replacement, registry_watermark_admits,
        RegistryAttachmentTarget, RegistryRecording, RegistryRecordingAction, RegistryReplacement,
        RegistryWatermark,
    },
    ownership::OwnerIdentity,
};
use layer2_core::agent_ownership::{Authority, OwnershipToken};

#[derive(Debug, Default)]
pub(super) struct AuthorityWatermark {
    pub(super) runtime_generation: u64,
    pub(super) authority_fence: u64,
    pub(super) fenced: bool,
    lost_conversation: Option<String>,
    recent_retained_publication: Option<RetainedPublication>,
}

#[derive(Debug)]
struct RetainedPublication {
    owner: OwnershipToken,
    conversation_id: String,
    runtime_generation: u64,
    authority_fence: u64,
    at: tokio::time::Instant,
}

impl AuthorityWatermark {
    // formal: no decision — Borrow the registry's retained loss coordinates.
    fn lost_recording(&self) -> (Option<&str>, u64, u64, bool) {
        (
            self.lost_conversation.as_deref(),
            self.runtime_generation,
            self.authority_fence,
            self.fenced,
        )
    }
}

struct IncomingConnection {
    reuse_existing: bool,
    capabilities: RuntimeCapabilities,
    input: ConversationInputSender,
    updates: mpsc::Receiver<ConversationUpdate>,
    recorder: Arc<dyn AgentUpdateRecorder>,
}

pub(super) fn validate_authority(
    state: &RegistryState,
    agent_id: &AgentId,
    runtime_generation: u64,
    authority_fence: u64,
) -> Result<(), LiveAgentRegistryError> {
    let observed = state
        .watermarks
        .get(agent_id)
        .map(|mark| RegistryWatermark {
            generation: mark.runtime_generation,
            fence: mark.authority_fence,
            fenced: mark.fenced,
        });
    registry_watermark_admits(runtime_generation, authority_fence, observed)
        .then_some(())
        .ok_or(LiveAgentRegistryError::StaleGeneration)
}

fn accept_authority(
    state: &mut RegistryState,
    agent_id: &AgentId,
    runtime_generation: u64,
    authority_fence: u64,
) {
    let watermark = state.watermarks.entry(agent_id.clone()).or_default();
    if (runtime_generation, authority_fence)
        > (watermark.runtime_generation, watermark.authority_fence)
    {
        *watermark = AuthorityWatermark {
            runtime_generation,
            authority_fence,
            ..AuthorityWatermark::default()
        };
    }
}

pub(super) fn fence_authority(
    state: &mut RegistryState,
    agent_id: &AgentId,
    runtime_generation: u64,
    authority_fence: u64,
) -> bool {
    let watermark = state.watermarks.entry(agent_id.clone()).or_default();
    if runtime_generation > watermark.runtime_generation
        || (runtime_generation == watermark.runtime_generation
            && authority_fence >= watermark.authority_fence)
    {
        watermark.runtime_generation = runtime_generation;
        watermark.authority_fence = authority_fence;
        watermark.fenced = true;
        watermark.lost_conversation = None;
        true
    } else {
        false
    }
}

pub(super) fn fence_lost_recording(
    state: &mut RegistryState,
    attachment: &LiveAgentAttachmentIdentity,
) {
    if let Some(watermark) = state
        .watermarks
        .get_mut(&attachment.agent_id)
        .filter(|watermark| {
            !watermark.fenced
                && watermark.runtime_generation == attachment.runtime_generation
                && watermark.authority_fence == attachment.authority_fence
        })
    {
        watermark.fenced = true;
        watermark.lost_conversation = Some(attachment.conversation_id.clone());
    }
}

impl LiveAgentRegistry {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn attach(
        self: &Arc<Self>,
        agent_id: AgentId,
        conversation_id: String,
        runtime_generation: u64,
        authority_fence: u64,
        capabilities: RuntimeCapabilities,
        input: ConversationInputSender,
        updates: mpsc::Receiver<ConversationUpdate>,
        recorder: Arc<dyn AgentUpdateRecorder>,
    ) -> Result<LiveAgentAttachment, LiveAgentRegistryError> {
        let manager_authority = self.attachment_owner(&agent_id)?;
        let mut state = self.lock();
        validate_authority(&state, &agent_id, runtime_generation, authority_fence)?;
        self.stage_connection(
            &mut state,
            LiveAgentTarget {
                agent_id,
                conversation_id,
                runtime_generation,
            },
            authority_fence,
            manager_authority,
            IncomingConnection {
                reuse_existing: true,
                capabilities,
                input,
                updates,
                recorder,
            },
        )
    }

    // formal: no decision — Read the prior retained publication and exact elapsed time for crate::sandbox::live_agents::input_rule::retained_repeat_open. | sandbox::live_agents::authority::tests::retained_repeat_pacing_uses_the_indexed_original_publication
    pub(crate) fn retained_repeat_delay_ms(
        &self,
        target: &LiveAgentTarget,
        owner: &OwnershipToken,
        fence: u64,
        active_turn: Option<u64>,
    ) -> Option<u64> {
        let state = self.lock();
        let watermark = state.watermarks.get(&target.agent_id)?;
        let previous = watermark.recent_retained_publication.as_ref()?;
        retained_repeat_open(
            InputRequest {
                conversation: &target.conversation_id,
                generation: target.runtime_generation,
                owner: Some(InputOwner::from(owner)),
                fence: Some(fence),
            },
            InputRequest {
                conversation: &previous.conversation_id,
                generation: previous.runtime_generation,
                owner: Some(InputOwner::from(&previous.owner)),
                fence: Some(previous.authority_fence),
            },
            previous.at.elapsed().as_millis(),
            active_turn,
        )
    }

    /// Install the exact receiver confirmed by a fresh retained-attachment readback.
    // formal: core — Check verified placement and the exact lost receiver with cma_operation_runner::fenced_timeout::start_agent_publication::registry_verified_placement before staging and publication. | sandbox::agent_worker_tests::sdk_conformance_tests::receiver_handoff_tests::closed_input_keeps_active_output_and_reconnects_for_the_waiting_message
    pub(crate) fn attach_verified_runtime(
        self: &Arc<Self>,
        witness: &RuntimeAttachmentWitness,
        input: ConversationInputSender,
        updates: mpsc::Receiver<ConversationUpdate>,
        recorder: Arc<dyn AgentUpdateRecorder>,
        pace_repeated_open: bool,
    ) -> Result<LiveAgentAttachment, LiveAgentRegistryError> {
        let target = LiveAgentTarget {
            agent_id: witness.agent.id.clone(),
            conversation_id: witness.attachment.conversation_id.clone(),
            runtime_generation: witness.attachment.conversation_generation,
        };
        let mut state = self.lock();
        let manager_authority = self
            .attachment_owner(&target.agent_id)?
            .ok_or(LiveAgentRegistryError::StaleGeneration)?;
        let placement = manager_authority
            .placement_target()
            .map(|placement| (placement.agent_id.as_str(), placement.sandbox_id.as_str()));
        let fence = witness.attachment.authority_fence;
        let recovering = match registry_verified_placement(
            (target.agent_id.as_str(), witness.sandbox.id.as_str()),
            placement,
            (&target.conversation_id, target.runtime_generation, fence),
            state
                .watermarks
                .get(&target.agent_id)
                .map(AuthorityWatermark::lost_recording),
        ) {
            RegistryVerifiedPlacement::Refuse => {
                return Err(LiveAgentRegistryError::StaleGeneration)
            }
            RegistryVerifiedPlacement::Recover => true,
            RegistryVerifiedPlacement::CheckWatermark => {
                validate_authority(&state, &target.agent_id, target.runtime_generation, fence)?;
                false
            }
        };
        let owner = manager_authority.token.clone();
        let attachment = self.stage_connection(
            &mut state,
            target,
            fence,
            Some(manager_authority),
            IncomingConnection {
                // A fresh transport Attach replaces the previous receiver.
                reuse_existing: false,
                capabilities: witness.agent.capabilities.clone(),
                input,
                updates,
                recorder,
            },
        )?;
        Self::publish_locked(&mut state, &attachment)?;
        let watermark = state
            .watermarks
            .get_mut(&attachment.agent_id)
            .expect("a published attachment has an authority watermark");
        if recovering {
            watermark.fenced = false;
            watermark.lost_conversation = None;
        }
        if pace_repeated_open {
            watermark.recent_retained_publication = Some(RetainedPublication {
                owner,
                conversation_id: attachment.conversation_id.clone(),
                runtime_generation: attachment.runtime_generation,
                authority_fence: attachment.authority_fence,
                at: tokio::time::Instant::now(),
            });
        }
        Ok(attachment)
    }

    // formal: core — Apply registry_replacement and registry_recording_action from cma_operation_runner::fenced_timeout::start_agent_registry to exact staged and published entries. | sandbox::live_agents::capacity::tests::closed_input_is_not_usable_while_the_recorder_lives
    fn stage_connection(
        self: &Arc<Self>,
        state: &mut RegistryState,
        target: LiveAgentTarget,
        authority_fence: u64,
        manager_authority: Option<Arc<Authority>>,
        connection: IncomingConnection,
    ) -> Result<LiveAgentAttachment, LiveAgentRegistryError> {
        let LiveAgentTarget {
            agent_id,
            conversation_id,
            runtime_generation,
        } = target;
        for existing in [&state.staged, &state.entries]
            .into_iter()
            .filter_map(|entries| entries.get(&agent_id))
        {
            match registry_replacement(
                RegistryAttachmentTarget {
                    conversation: &existing.conversation_id,
                    generation: existing.runtime_generation,
                    fence: existing.authority_fence,
                },
                RegistryAttachmentTarget {
                    conversation: &conversation_id,
                    generation: runtime_generation,
                    fence: authority_fence,
                },
            ) {
                RegistryReplacement::Stale => return Err(LiveAgentRegistryError::StaleGeneration),
                RegistryReplacement::DifferentConversation => {
                    return Err(LiveAgentRegistryError::ConversationMismatch)
                }
                RegistryReplacement::Earlier => continue,
                RegistryReplacement::Exact => {}
            }
            let old = existing.manager_authority.as_ref();
            let new = manager_authority.as_ref();
            let mut observed = RegistryRecording {
                existing: old.map(|owner| registry_owner_identity(&owner.token)),
                incoming: new.map(|owner| registry_owner_identity(&owner.token)),
                incoming_current: None,
                existing_current: None,
                same_instance: old.zip(new).is_some_and(|(old, new)| Arc::ptr_eq(old, new)),
                reuse_allowed: connection.reuse_existing,
                recording: None,
            };
            loop {
                match registry_recording_action(observed) {
                    RegistryRecordingAction::ReadIncoming => {
                        observed.incoming_current = new.map(|owner| owner.is_current());
                    }
                    RegistryRecordingAction::ReadRecording => {
                        observed.recording = Some((
                            !existing.task.is_finished(),
                            !existing.input.input.is_closed(),
                        ));
                    }
                    RegistryRecordingAction::ReadExisting => {
                        observed.existing_current = old.map(|owner| owner.is_current());
                    }
                    RegistryRecordingAction::Reuse => {
                        return Ok(attachment(&agent_id, existing, false))
                    }
                    RegistryRecordingAction::Continue => break,
                    RegistryRecordingAction::Stale => {
                        return Err(LiveAgentRegistryError::StaleGeneration)
                    }
                }
            }
        }
        accept_authority(state, &agent_id, runtime_generation, authority_fence);

        let nonce = self.next_nonce.fetch_add(1, Ordering::Relaxed) + 1;
        let (activate, activated) = oneshot::channel();
        let task = spawn_update_task(
            Arc::downgrade(self),
            activated,
            connection.updates,
            connection.recorder,
        );
        let entry = RegistryEntry {
            manager_authority,
            conversation_id: conversation_id.clone(),
            runtime_generation,
            authority_fence,
            capabilities: connection.capabilities,
            input: AttachmentInput {
                input: connection.input,
                activation: Some(activate),
            },
            published: false,
            nonce,
            task,
        };
        if let Some(replaced) = state.staged.insert(agent_id.clone(), entry) {
            replaced.task.abort();
        }
        Ok(LiveAgentAttachment {
            agent_id,
            conversation_id,
            runtime_generation,
            authority_fence,
            nonce,
            inserted: true,
        })
    }
}

// formal: no decision — Borrow the exact task owner token for the recording rule.
pub(super) fn registry_owner_identity(token: &OwnershipToken) -> OwnerIdentity<'_> {
    OwnerIdentity {
        agent_id: token.agent_id.as_str(),
        instance_id: &token.instance_id,
        epoch: token.epoch,
        protocol: token.protocol,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl LiveAgentRegistry {
        pub(crate) fn published_target_is_attached(&self, target: &LiveAgentTarget) -> bool {
            self.target_is_attached(target)
        }

        pub(crate) fn staged_attachment(
            &self,
            target: &LiveAgentTarget,
            authority_fence: u64,
        ) -> Result<Option<LiveAgentAttachment>, LiveAgentRegistryError> {
            let mut state = self.lock();
            validate_authority(
                &state,
                &target.agent_id,
                target.runtime_generation,
                authority_fence,
            )?;
            let Some(entry) = state.staged.get_mut(&target.agent_id) else {
                return Ok(None);
            };
            validate_replacement(
                entry,
                &target.conversation_id,
                target.runtime_generation,
                authority_fence,
            )?;
            if entry.input.activation.is_none()
                || entry.runtime_generation != target.runtime_generation
                || entry.input.sender().is_none()
                || entry.task.is_finished()
            {
                return Ok(None);
            }
            entry.authority_fence = authority_fence;
            let attachment = attachment(&target.agent_id, entry, false);
            accept_authority(
                &mut state,
                &target.agent_id,
                target.runtime_generation,
                authority_fence,
            );
            Ok(Some(attachment))
        }

        pub(crate) fn begin_recovery(
            self: &Arc<Self>,
            target: &LiveAgentTarget,
            fence: u64,
            capabilities: RuntimeCapabilities,
            updates: mpsc::Receiver<ConversationUpdate>,
            recorder: Arc<dyn AgentUpdateRecorder>,
        ) -> Result<RecoveryOutput, LiveAgentRegistryError> {
            let manager_authority = self.attachment_owner(&target.agent_id)?;
            let mut state = self.lock();
            validate_authority(&state, &target.agent_id, target.runtime_generation, fence)?;
            for entry in [&state.staged, &state.entries]
                .into_iter()
                .filter_map(|entries| entries.get(&target.agent_id))
            {
                validate_replacement(
                    entry,
                    &target.conversation_id,
                    target.runtime_generation,
                    fence,
                )?;
                if exact_authority(entry, target.runtime_generation, fence) {
                    return Err(LiveAgentRegistryError::StaleGeneration);
                }
            }
            accept_authority(
                &mut state,
                &target.agent_id,
                target.runtime_generation,
                fence,
            );
            let (activate, activated) = oneshot::channel();
            let (task, stopped) =
                updates::spawn_observed(Arc::downgrade(self), activated, updates, recorder);
            // Shut down the temporary writer before staging. Publication must
            // refuse this entry until reconnect supplies a live input writer.
            let writer_runtime = tokio::runtime::Builder::new_current_thread()
                .build()
                .expect("create the recovery fixture writer runtime");
            let input = {
                let _entered = writer_runtime.enter();
                ConversationInputSender::spawn(1, |_| async { unreachable!() })
            };
            writer_runtime.shutdown_background();
            assert!(input.is_closed());
            let entry = RegistryEntry {
                manager_authority,
                conversation_id: target.conversation_id.clone(),
                runtime_generation: target.runtime_generation,
                authority_fence: fence,
                capabilities,
                input: AttachmentInput {
                    input,
                    activation: None,
                },
                published: false,
                nonce: self.next_nonce.fetch_add(1, Ordering::Relaxed) + 1,
                task,
            };
            let attachment = attachment(&target.agent_id, &entry, true);
            if let Some(previous) = state.entries.remove(&target.agent_id) {
                previous.task.abort();
            }
            if let Some(previous) = state.staged.insert(target.agent_id.clone(), entry) {
                previous.task.abort();
            }
            let _ = activate.send(attachment.identity());
            Ok(RecoveryOutput {
                registry: self.clone(),
                attachment,
                stopped,
                armed: true,
            })
        }
    }

    pub(crate) struct RecoveryOutput {
        registry: Arc<LiveAgentRegistry>,
        attachment: LiveAgentAttachment,
        stopped: oneshot::Receiver<()>,
        armed: bool,
    }

    impl RecoveryOutput {
        pub(crate) fn attachment(&self) -> &LiveAgentAttachment {
            &self.attachment
        }

        pub(crate) async fn stopped(&mut self) {
            let _ = (&mut self.stopped).await;
        }

        pub(crate) fn finish(
            mut self,
            input: ConversationInputSender,
        ) -> Result<LiveAgentAttachment, LiveAgentRegistryError> {
            let attachment = &self.attachment;
            {
                let mut state = self.registry.lock();
                self.registry.attachment_owner(&attachment.agent_id)?;
                validate_authority(
                    &state,
                    &attachment.agent_id,
                    attachment.runtime_generation,
                    attachment.authority_fence,
                )?;
                exact_entry(&state.staged, attachment)
                    .filter(|entry| entry.input.activation.is_none() && !entry.task.is_finished())
                    .ok_or(LiveAgentRegistryError::NotAttached)?;
                state
                    .staged
                    .get_mut(&attachment.agent_id)
                    .expect("exact staged attachment exists")
                    .input
                    .input = input;
            }
            self.armed = false;
            Ok(attachment.clone())
        }
    }

    impl Drop for RecoveryOutput {
        fn drop(&mut self) {
            if self.armed {
                self.registry.rollback(&self.attachment);
            }
        }
    }

    #[test]
    fn recorder_loss_is_exact_and_an_equal_control_fence_takes_precedence() {
        let mut state = RegistryState::default();
        let mut target = LiveAgentTarget {
            agent_id: AgentId::generate(),
            conversation_id: "retained-conversation".into(),
            runtime_generation: 3,
        };
        let ended = LiveAgentAttachmentIdentity {
            agent_id: target.agent_id.clone(),
            conversation_id: target.conversation_id.clone(),
            runtime_generation: 3,
            authority_fence: 7,
            nonce: 1,
        };
        accept_authority(&mut state, &target.agent_id, 3, 7);
        fence_lost_recording(&mut state, &ended);
        let may_recover = |state: &RegistryState, target: &LiveAgentTarget, fence| {
            registry_verified_placement(
                (target.agent_id.as_str(), "sandbox"),
                Some((target.agent_id.as_str(), "sandbox")),
                (&target.conversation_id, target.runtime_generation, fence),
                state
                    .watermarks
                    .get(&target.agent_id)
                    .map(AuthorityWatermark::lost_recording),
            ) == RegistryVerifiedPlacement::Recover
        };
        assert!(may_recover(&state, &target, 7));
        assert!(!may_recover(&state, &target, 6));
        assert_eq!(
            validate_authority(&state, &target.agent_id, 3, 7),
            Err(LiveAgentRegistryError::StaleGeneration)
        );
        target.runtime_generation = 2;
        assert!(!may_recover(&state, &target, 7));
        target.runtime_generation = 3;
        target.conversation_id = "different-conversation".into();
        assert!(!may_recover(&state, &target, 7));
        target.conversation_id = ended.conversation_id.clone();

        assert!(fence_authority(&mut state, &target.agent_id, 3, 7));
        fence_lost_recording(&mut state, &ended);
        assert!(!may_recover(&state, &target, 7));
        assert_eq!(
            validate_authority(&state, &target.agent_id, 3, 7),
            Err(LiveAgentRegistryError::StaleGeneration)
        );
        assert_eq!(validate_authority(&state, &target.agent_id, 3, 8), Ok(()));
    }

    #[test]
    fn retained_repeat_pacing_uses_the_indexed_original_publication() {
        let registry = LiveAgentRegistry::default();
        let target = LiveAgentTarget {
            agent_id: AgentId::generate(),
            conversation_id: "retained-conversation".into(),
            runtime_generation: 3,
        };
        let owner = OwnershipToken {
            agent_id: target.agent_id.clone(),
            instance_id: "member".into(),
            epoch: 1,
            protocol: layer2_core::agent_ownership::PROTOCOL_VERSION,
        };
        let pace = |target, owner, fence, active| {
            registry.retained_repeat_delay_ms(target, owner, fence, active)
        };
        assert_eq!(pace(&target, &owner, 7, None), None);
        registry.lock().watermarks.insert(
            target.agent_id.clone(),
            AuthorityWatermark {
                recent_retained_publication: Some(RetainedPublication {
                    owner: owner.clone(),
                    conversation_id: target.conversation_id.clone(),
                    runtime_generation: target.runtime_generation,
                    authority_fence: 7,
                    at: tokio::time::Instant::now(),
                }),
                ..AuthorityWatermark::default()
            },
        );
        assert!(matches!(pace(&target, &owner, 7, None), Some(1..=5000)));
        assert_eq!(pace(&target, &owner, 8, None), None);
        assert_eq!(pace(&target, &owner, 7, Some(9)), None);
        let wrong = OwnershipToken {
            epoch: 2,
            ..owner.clone()
        };
        assert_eq!(pace(&target, &wrong, 7, None), None);
        let wrong = LiveAgentTarget {
            runtime_generation: 4,
            ..target.clone()
        };
        assert_eq!(pace(&wrong, &owner, 7, None), None);
    }
}
