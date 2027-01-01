use super::*;
use crate::handoff_recovery::recovery_response;
use crate::live_recovery::{self, RetirementState};
use crate::live_recovery_selection::{
    reconnect_target_matches, unresolved_receiver, AttachmentIdentity, AttachmentSlot,
    ConnectionEnd, ReceiverObservation,
};

impl<Host: RegistryHost> LiveAgentRegistry<Host> {
    // formal: core — Check the exact current owner after validating the target and the captured channel. | ownership::recording_owner
    pub(super) async fn reconnect_target(
        &self,
        target: &AgentRuntimeTarget,
        writer: Option<&ConversationInputSender>,
    ) -> Result<(), AgentRuntimeError> {
        let (identity, owner, source) = {
            let state = self.lock();
            let entry = state
                .entries
                .get(&target.agent_id)
                .ok_or(AgentRuntimeError::NotFound)?;
            let source = live_recovery::reconnect_retained(
                (&target.conversation_id, target.runtime_generation),
                (&entry.conversation_id, entry.runtime_generation),
                || writer.map(|writer| entry.input.input.same_channel(writer)),
            )?;
            let identity = LiveAgentAttachmentIdentity {
                agent_id: target.agent_id.clone(),
                conversation_id: target.conversation_id.clone(),
                runtime_generation: target.runtime_generation,
                authority_fence: entry.authority_fence,
                nonce: entry.nonce,
            };
            let owner = entry.manager_authority.clone();
            if owner.as_ref().is_some_and(|owner| {
                let caller = layer2_core::agent_ownership::execution_authority();
                !crate::ownership::authority_is_current(&owner.token, caller.as_deref())
            }) {
                return Err(AgentRuntimeError::StaleGeneration);
            }
            (identity, owner, source)
        };
        if let Some(owner) = owner {
            owner
                .run(self.end_connection(identity, source))
                .await
                .map_err(|_| AgentRuntimeError::StaleGeneration)?;
        } else {
            self.end_connection(identity, source).await;
        }
        Ok(())
    }

    // formal: no decision — Install the supplied durable loss handler once.
    pub fn install_connection_loss_handler(
        &self,
        handler: Arc<dyn LiveAgentConnectionLossHandler<Host>>,
    ) -> bool {
        self.loss_handler.set(handler).is_ok()
    }

    // formal: no decision — Forward the actual attachment with the recorder termination tag.
    pub async fn connection_ended(&self, attachment: LiveAgentAttachmentIdentity) {
        self.end_connection(attachment, ConnectionEnd::Recorder)
            .await;
    }

    // formal: core — Retire the exact attachment before notifying the selected handler outside the lock. | live_recovery_selection::retirement_action
    async fn end_connection(&self, attachment: LiveAgentAttachmentIdentity, source: ConnectionEnd) {
        let handler = {
            let mut state = self.lock();
            live_recovery::retire(&mut *state, &attachment, source, || {
                self.loss_handler.get().cloned()
            })
        };
        if let Some(handler) = handler {
            handler.connection_lost(attachment).await;
        }
    }
}

impl RetirementState for RegistryState {
    // formal: no decision — Project the original published entry and visibility flag.
    fn published(&self, agent: &AgentId) -> Option<(AttachmentIdentity<'_>, bool)> {
        self.entries
            .get(agent)
            .map(|entry| (entry.recovery_identity(), entry.published))
    }

    // formal: no decision — Project the original staged entry and presence of its activation channel.
    fn staged(&self, agent: &AgentId) -> Option<(AttachmentIdentity<'_>, bool)> {
        self.staged
            .get(agent)
            .map(|entry| (entry.recovery_identity(), entry.input.activation.is_some()))
    }

    // formal: no decision — Project the retained generation, authority fence and fenced flag.
    fn watermark(&self, agent: &AgentId) -> Option<(u64, u64, bool)> {
        self.watermarks.get(agent).map(|watermark| {
            (
                watermark.runtime_generation,
                watermark.authority_fence,
                watermark.fenced,
            )
        })
    }

    // formal: core — Mark only the original checked recorder-loss watermark. | live_recovery_selection::live_recovery_watermark
    fn fence_recorder(&mut self, attachment: &LiveAgentAttachmentIdentity) {
        super::authority::fence_lost_recording(self, attachment);
    }

    // formal: core — Apply the original equal-or-newer authority mark to the retained Agent. | live_recovery_selection::registry_watermark_order
    fn fence_authority(&mut self, attachment: &LiveAgentAttachmentIdentity) {
        super::fence_authority(
            self,
            &attachment.agent_id,
            attachment.runtime_generation,
            attachment.authority_fence,
        );
    }

    // formal: no decision — Remove the supplied published Agent key.
    fn remove_published(&mut self, agent: &AgentId) {
        self.entries.remove(agent);
    }

    // formal: no decision — Remove the supplied staged Agent key.
    fn remove_staged(&mut self, agent: &AgentId) {
        self.staged.remove(agent);
    }
}

impl super::LiveAgentAttachment {
    // formal: no decision — Project all fields of the original attachment identity.
    pub fn identity(&self) -> LiveAgentAttachmentIdentity {
        LiveAgentAttachmentIdentity {
            agent_id: self.agent_id.clone(),
            conversation_id: self.conversation_id.clone(),
            runtime_generation: self.runtime_generation,
            authority_fence: self.authority_fence,
            nonce: self.nonce,
        }
    }
}

impl<Host: RegistryHost> LiveAgentRegistry<Host> {
    // formal: core — Keep owner admission before the checked unresolved-receiver observation and apply the original installed handler effect. | live_recovery_selection::unresolved_receiver
    pub(super) async fn recover_unresolved(&self, target: &AgentRuntimeTarget) {
        // Only the current execution owner may route recovery for this command.
        if recovery_response(self.attachment_owner(&target.agent_id))
            .flatten()
            .is_none()
        {
            tracing::info!(target: "cma::sandbox::live_agents::recovery::missing", agent_id = %target.agent_id, reason = "owner_mismatch",
                "Claimed command attachment recovery deferred");
            return;
        }
        if self.unresolved_reason(target).is_none() {
            return;
        }
        self.host.before_missing_attachment().await;
        if let Some(handler) = self.loss_handler.get() {
            handler.missing_attachment(target, self).await;
        }
    }

    // formal: core — Preserve absent and staged observations and check the exact current receiver under the original guard. | live_recovery_selection::unresolved_receiver
    pub fn unresolved_reason(&self, target: &AgentRuntimeTarget) -> Option<&'static str> {
        let state = self.lock();
        let observed = match state.entries.get(&target.agent_id) {
            None => ReceiverObservation::Absent {
                staged: state.staged.contains_key(&target.agent_id),
            },
            Some(entry) => receiver_observation(target, entry),
        };
        unresolved_receiver(observed)
    }
}

// formal: core — Bind the current target before observing the manager or sender. | live_recovery_selection::reconnect_target_matches
fn receiver_observation(target: &AgentRuntimeTarget, entry: &RegistryEntry) -> ReceiverObservation {
    if !reconnect_target_matches(
        (&target.conversation_id, target.runtime_generation),
        (&entry.conversation_id, entry.runtime_generation),
    ) {
        return ReceiverObservation::StaleTarget;
    }
    if entry
        .manager_authority
        .as_ref()
        .is_some_and(|owner| !owner.is_current())
    {
        return ReceiverObservation::StaleOwner;
    }
    ReceiverObservation::Retained {
        published: entry.published,
        sender_open: entry.published && entry.input.sender().is_some(),
    }
}

impl<Host: RegistryHost> LiveAgentRegistry<Host> {
    /// Clone the writer of the exact published receiver under the original guard.
    // formal: core — Clone the sender only for the exact published receipt while the original registry guard is held. | live_recovery_selection::live_recovery_attachment
    pub fn published_input(
        &self,
        attachment: &LiveAgentAttachmentIdentity,
    ) -> Option<ConversationInputSender> {
        let state = self.lock();
        state
            .entries
            .get(&attachment.agent_id)
            .filter(|entry| {
                crate::live_recovery_selection::live_recovery_attachment(
                    AttachmentIdentity {
                        conversation: &attachment.conversation_id,
                        generation: attachment.runtime_generation,
                        fence: attachment.authority_fence,
                        nonce: attachment.nonce,
                    },
                    entry.recovery_identity(),
                    AttachmentSlot::Published {
                        visible: entry.published,
                    },
                )
            })
            .and_then(|entry| entry.input.sender().cloned())
    }
}
