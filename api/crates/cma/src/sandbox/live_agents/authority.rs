use super::*;
use crate::store::agent_runtime_attachment::RuntimeAttachmentWitness;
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
        self.fenced
            && self.runtime_generation == target.runtime_generation
            && self.authority_fence == fence
            && self.lost_conversation.as_deref() == Some(target.conversation_id.as_str())
    }
}

struct IncomingConnection {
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
    if runtime_generation == 0 || authority_fence == 0 {
        return Err(LiveAgentRegistryError::StaleGeneration);
    }
    if state.watermarks.get(agent_id).is_some_and(|watermark| {
        runtime_generation < watermark.runtime_generation
            || (runtime_generation == watermark.runtime_generation
                && (authority_fence < watermark.authority_fence
                    || (watermark.fenced && authority_fence == watermark.authority_fence)))
    }) {
        return Err(LiveAgentRegistryError::StaleGeneration);
    }
    Ok(())
}

pub(super) fn accept_authority(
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
                owner.placement_target().is_some_and(|placement| {
                    placement.agent_id == target.agent_id
                        && placement.sandbox_id == witness.sandbox.id
                })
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
            match (&existing.manager_authority, &manager_authority) {
                (Some(old), Some(new)) if new.is_current() => {
                    let same_owner = Arc::ptr_eq(old, new);
                    if same_owner && !existing.task.is_finished() {
                        return Ok(attachment(&agent_id, existing, false));
                    }
                    if !same_owner && (old.is_current() || old.token == new.token) {
                        return Err(LiveAgentRegistryError::StaleGeneration);
                    }
                }
                (None, Some(new)) if new.is_current() => {}
                (None, None) => return Ok(attachment(&agent_id, existing, false)),
                _ => return Err(LiveAgentRegistryError::StaleGeneration),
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
            input: AttachmentInput::Connected {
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
