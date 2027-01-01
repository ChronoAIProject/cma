use super::*;
use crate::live_authority::{self, publish_verified, staged_candidate};
use crate::live_recovery_selection::{runtime_placement_matches, StagingOwner};
use crate::live_registry_rules::{
    registry_next_nonce, registry_related_owner, registry_stage_owner, RegistryStageOwner,
};

pub(super) use crate::live_authority::AuthorityWatermark;

/// Exact receiver fields borrowed from the adapter's committed attachment witness.
pub struct VerifiedRuntimeAttachment<'a> {
    pub agent: &'a AgentId,
    pub sandbox: &'a layer2_core::SandboxId,
    pub conversation: &'a str,
    pub generation: u64,
    pub fence: u64,
    pub capabilities: &'a RuntimeCapabilities,
}

struct IncomingConnection {
    reuse_existing: bool,
    capabilities: RuntimeCapabilities,
    input: ConversationInputSender,
    updates: mpsc::Receiver<ConversationUpdate>,
    recorder: Arc<dyn AgentUpdateRecorder>,
}

// formal: core — Validate the exact Agent-keyed watermark against the supplied coordinates. | live_recovery_selection::registry_authority_admitted
pub(super) fn validate_authority(
    state: &RegistryState,
    agent_id: &AgentId,
    runtime_generation: u64,
    authority_fence: u64,
) -> Result<(), LiveAgentRegistryError> {
    live_authority::validate_authority(
        state.watermarks.get(agent_id),
        runtime_generation,
        authority_fence,
    )
}

// formal: core — Update only the supplied Agent key through the accepted watermark ordering. | live_recovery_selection::registry_watermark_order
pub(super) fn accept_authority(
    state: &mut RegistryState,
    agent_id: &AgentId,
    runtime_generation: u64,
    authority_fence: u64,
) {
    state
        .watermarks
        .entry(agent_id.clone())
        .or_default()
        .accept(runtime_generation, authority_fence);
}

// formal: core — Apply the existing equal-or-newer fence to the supplied Agent key. | live_recovery_selection::registry_watermark_order
pub(super) fn fence_authority(
    state: &mut RegistryState,
    agent_id: &AgentId,
    runtime_generation: u64,
    authority_fence: u64,
) -> bool {
    state
        .watermarks
        .entry(agent_id.clone())
        .or_default()
        .fence(runtime_generation, authority_fence)
}

// formal: core — Mark recorder loss only on the exact existing Agent watermark. | live_recovery_selection::live_recovery_watermark
pub(super) fn fence_lost_recording(
    state: &mut RegistryState,
    attachment: &LiveAgentAttachmentIdentity,
) {
    if let Some(watermark) = state.watermarks.get_mut(&attachment.agent_id) {
        watermark.fence_lost_recording(attachment);
    }
}

impl<Host: RegistryHost> LiveAgentRegistry<Host> {
    #[allow(clippy::too_many_arguments)]
    // formal: core — Capture the original owner, check its watermark and stage the existing receiver with reuse enabled. | live_recovery_selection::registry_authority_admitted
    pub fn attach(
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
    // formal: core — Check the real witness placement, publish the new receiver and clear the exact recorder-loss watermark on success. | live_recovery_selection::runtime_placement_matches
    pub fn attach_verified(
        self: &Arc<Self>,
        witness: VerifiedRuntimeAttachment<'_>,
        input: ConversationInputSender,
        updates: mpsc::Receiver<ConversationUpdate>,
        recorder: Arc<dyn AgentUpdateRecorder>,
    ) -> Result<LiveAgentAttachment, LiveAgentRegistryError> {
        let target = LiveAgentTarget {
            agent_id: witness.agent.clone(),
            conversation_id: witness.conversation.to_owned(),
            runtime_generation: witness.generation,
        };
        let mut state = self.lock();
        let manager_authority = self
            .attachment_owner(&target.agent_id)?
            .filter(|owner| {
                runtime_placement_matches(
                    (target.agent_id.as_str(), witness.sandbox.as_str()),
                    owner.placement_target().map(|placement| {
                        (placement.agent_id.as_str(), placement.sandbox_id.as_str())
                    }),
                )
            })
            .ok_or(LiveAgentRegistryError::StaleGeneration)?;
        let fence = witness.fence;
        publish_verified(
            &mut *state,
            (witness.conversation, target.runtime_generation, fence),
            |state| state.watermarks.get_mut(witness.agent),
            |state| {
                let attachment = self.stage_connection(
                    state,
                    target,
                    fence,
                    Some(manager_authority),
                    IncomingConnection {
                        // A fresh transport Attach replaces the previous receiver.
                        reuse_existing: false,
                        capabilities: witness.capabilities.clone(),
                        input,
                        updates,
                        recorder,
                    },
                )?;
                Self::publish_locked(state, &attachment)?;
                Ok(attachment)
            },
        )
    }

    // formal: core — Keep the first error from the staged and published scan. Only a fresh attachment accepts the watermark, allocates the receipt nonce and starts a recording. | live_registry_rules::registry_next_nonce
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
        let existing = [&state.staged, &state.entries]
            .into_iter()
            .filter_map(|entries| entries.get(&agent_id));
        if let Some(existing) = staged_candidate(
            (&conversation_id, runtime_generation, authority_fence),
            connection.reuse_existing,
            existing,
            |entry| {
                (
                    &entry.conversation_id,
                    entry.runtime_generation,
                    entry.authority_fence,
                )
            },
            |entry| staging_owner(entry, manager_authority.as_ref(), connection.reuse_existing),
        )? {
            return Ok(attachment(&agent_id, existing, false));
        }
        accept_authority(state, &agent_id, runtime_generation, authority_fence);

        let previous_nonce = self.next_nonce.fetch_add(1, Ordering::Relaxed);
        // Keep the original profile's overflow behavior after the atomic increment.
        let nonce = registry_next_nonce(previous_nonce).unwrap_or_else(|| previous_nonce + 1);
        let (activate, activated) = oneshot::channel();
        let task = Host::spawn_recorder(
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

// formal: core — Observe the requested owner first, then check the reached task or former owner for that exact pair. | live_registry_rules::registry_stage_owner
fn staging_owner(
    entry: &RegistryEntry,
    manager: Option<&Arc<Authority>>,
    reuse_existing: bool,
) -> StagingOwner {
    let incoming = manager.map(|owner| (owner, owner.is_current()));
    match registry_stage_owner(entry.manager_authority.as_ref(), incoming) {
        RegistryStageOwner::Local => StagingOwner::Local,
        RegistryStageOwner::Adopting => StagingOwner::Adopting,
        RegistryStageOwner::Compare { retained, requested } => registry_related_owner(
            Arc::ptr_eq(retained, requested),
            reuse_existing,
            ownership::stamp(&retained.token),
            ownership::stamp(&requested.token),
            || entry.task.is_finished(),
            || retained.is_current(),
        ),
        RegistryStageOwner::Unavailable => StagingOwner::Unavailable,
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
        assert!(state.watermarks[&target.agent_id].lost_recording_matches((
            &target.conversation_id,
            target.runtime_generation,
            7
        )));
        assert!(!state.watermarks[&target.agent_id].lost_recording_matches((
            &target.conversation_id,
            target.runtime_generation,
            6
        )));
        assert_eq!(
            validate_authority(&state, &target.agent_id, 3, 7),
            Err(LiveAgentRegistryError::StaleGeneration)
        );
        target.runtime_generation = 2;
        assert!(!state.watermarks[&target.agent_id].lost_recording_matches((
            &target.conversation_id,
            target.runtime_generation,
            7
        )));
        target.runtime_generation = 3;
        target.conversation_id = "different-conversation".into();
        assert!(!state.watermarks[&target.agent_id].lost_recording_matches((
            &target.conversation_id,
            target.runtime_generation,
            7
        )));
        target.conversation_id = ended.conversation_id.clone();

        assert!(fence_authority(&mut state, &target.agent_id, 3, 7));
        fence_lost_recording(&mut state, &ended);
        assert!(!state.watermarks[&target.agent_id].lost_recording_matches((
            &target.conversation_id,
            target.runtime_generation,
            7
        )));
        assert_eq!(
            validate_authority(&state, &target.agent_id, 3, 7),
            Err(LiveAgentRegistryError::StaleGeneration)
        );
        assert_eq!(validate_authority(&state, &target.agent_id, 3, 8), Ok(()));
    }
}
