use super::*;
use crate::store::agent_runtime_attachment::RuntimeAttachmentWitness;
use cma_conversation_service::live_recovery_selection::{
    live_recovery_watermark, lost_recording, registry_authority_admitted, registry_watermark_order,
    runtime_placement_matches, staging_action, RegistryWatermarkOrder, StagingAction, StagingOwner,
};
use layer2_core::agent_ownership::Authority;

#[derive(Debug, Default)]
pub(super) struct AuthorityWatermark {
    pub(super) runtime_generation: u64,
    pub(super) authority_fence: u64,
    pub(super) fenced: bool,
    lost_conversation: Option<String>,
}

impl AuthorityWatermark {
    fn lost_recording_matches(&self, target: &LiveAgentTarget, fence: u64) -> bool {
        lost_recording(
            (&target.conversation_id, target.runtime_generation, fence),
            (self.lost_conversation.as_deref(), self.runtime_generation, self.authority_fence, self.fenced),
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
    let watermark = state.watermarks.get(agent_id).map(|watermark| {
        (watermark.runtime_generation, watermark.authority_fence, watermark.fenced)
    });
    if !registry_authority_admitted((runtime_generation, authority_fence), watermark) {
        return Err(LiveAgentRegistryError::StaleGeneration);
    }
    Ok(())
}

fn accept_authority(
    state: &mut RegistryState,
    agent_id: &AgentId,
    runtime_generation: u64,
    authority_fence: u64,
) {
    let watermark = state.watermarks.entry(agent_id.clone()).or_default();
    if registry_watermark_order(
        (runtime_generation, authority_fence),
        (watermark.runtime_generation, watermark.authority_fence),
    ) == RegistryWatermarkOrder::Newer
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
    if registry_watermark_order(
        (runtime_generation, authority_fence),
        (watermark.runtime_generation, watermark.authority_fence),
    ) != RegistryWatermarkOrder::Older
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
            live_recovery_watermark(
                attachment.runtime_generation,
                attachment.authority_fence,
                Some((watermark.runtime_generation, watermark.authority_fence, watermark.fenced)),
            )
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

    /// Install the exact receiver confirmed by a fresh retained-attachment readback.
    pub(crate) fn attach_verified_runtime(
        self: &Arc<Self>,
        witness: &RuntimeAttachmentWitness,
        input: ConversationInputSender,
        updates: mpsc::Receiver<ConversationUpdate>,
        recorder: Arc<dyn AgentUpdateRecorder>,
    ) -> Result<LiveAgentAttachment, LiveAgentRegistryError> {
        let target = LiveAgentTarget {
            agent_id: witness.agent.id.clone(),
            conversation_id: witness.attachment.conversation_id.clone(),
            runtime_generation: witness.attachment.conversation_generation,
        };
        let mut state = self.lock();
        let manager_authority = self
            .attachment_owner(&target.agent_id)?
            .filter(|owner| {
                runtime_placement_matches(
                    (target.agent_id.as_str(), witness.sandbox.id.as_str()),
                    owner.placement_target().map(|placement| {
                        (placement.agent_id.as_str(), placement.sandbox_id.as_str())
                    }),
                )
            })
            .ok_or(LiveAgentRegistryError::StaleGeneration)?;
        let fence = witness.attachment.authority_fence;
        let recovering = state
            .watermarks
            .get(&target.agent_id)
            .is_some_and(|watermark| watermark.lost_recording_matches(&target, fence));
        if !recovering {
            validate_authority(&state, &target.agent_id, target.runtime_generation, fence)?;
        }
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
        if recovering {
            let watermark = state
                .watermarks
                .get_mut(&attachment.agent_id)
                .expect("recording loss is tracked");
            watermark.fenced = false;
            watermark.lost_conversation = None;
        }
        Ok(attachment)
    }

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
            validate_replacement(
                existing,
                &conversation_id,
                runtime_generation,
                authority_fence,
            )?;
            if !exact_authority(existing, runtime_generation, authority_fence) {
                continue;
            }
            let owner = match (&existing.manager_authority, &manager_authority) {
                (Some(old), Some(new)) if new.is_current() => {
                    if Arc::ptr_eq(old, new) {
                        StagingOwner::Same {
                            task_finished: connection.reuse_existing.then(|| existing.task.is_finished()),
                        }
                    } else {
                        let former_current = old.is_current();
                        StagingOwner::Different {
                            former_current,
                            same_token: !former_current
                                && ownership::exact_ownership_token(&old.token, Some(&new.token)),
                        }
                    }
                }
                (None, Some(new)) if new.is_current() => StagingOwner::Adopting,
                (None, None) => StagingOwner::Local,
                _ => StagingOwner::Unavailable,
            };
            match staging_action(connection.reuse_existing, owner) {
                StagingAction::Reuse => return Ok(attachment(&agent_id, existing, false)),
                StagingAction::Insert => {}
                StagingAction::Refuse => return Err(LiveAgentRegistryError::StaleGeneration),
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
        assert!(state.watermarks[&target.agent_id].lost_recording_matches(&target, 7));
        assert!(!state.watermarks[&target.agent_id].lost_recording_matches(&target, 6));
        assert_eq!(
            validate_authority(&state, &target.agent_id, 3, 7),
            Err(LiveAgentRegistryError::StaleGeneration)
        );
        target.runtime_generation = 2;
        assert!(!state.watermarks[&target.agent_id].lost_recording_matches(&target, 7));
        target.runtime_generation = 3;
        target.conversation_id = "different-conversation".into();
        assert!(!state.watermarks[&target.agent_id].lost_recording_matches(&target, 7));
        target.conversation_id = ended.conversation_id.clone();

        assert!(fence_authority(&mut state, &target.agent_id, 3, 7));
        fence_lost_recording(&mut state, &ended);
        assert!(!state.watermarks[&target.agent_id].lost_recording_matches(&target, 7));
        assert_eq!(
            validate_authority(&state, &target.agent_id, 3, 7),
            Err(LiveAgentRegistryError::StaleGeneration)
        );
        assert_eq!(validate_authority(&state, &target.agent_id, 3, 8), Ok(()));
    }
}
