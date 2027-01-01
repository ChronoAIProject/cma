use super::input_rule::can_reuse_recording;
use super::*;

impl LiveAgentRegistry {
    /// EOF can finish while the durable step is still PublishConnection. Recheck
    /// after its commit, when recovery can no longer be mistaken for pending work.
    pub(crate) async fn recover_lost_publication(&self, attachment: &LiveAgentAttachment) {
        if let Some(next_fence) = attachment.authority_fence.checked_add(1) {
            self.recover_after_work(attachment, next_fence).await;
        }
    }

    // formal: blocked — Astra, local registry observation. Read published identity for the newer-fence refusal even while its sender is closed. | sandbox::live_agents::capacity::tests::closed_input_is_not_usable_while_the_recorder_lives
    pub(crate) fn published_attachment(
        &self,
        target: &LiveAgentTarget,
    ) -> Option<LiveAgentAttachment> {
        let state = self.lock();
        state
            .entries
            .get(&target.agent_id)
            .filter(|entry| {
                entry.published
                    && entry.conversation_id == target.conversation_id
                    && entry.runtime_generation == target.runtime_generation
                    && entry
                        .manager_authority
                        .as_ref()
                        .is_none_or(|owner| owner.is_current())
            })
            .map(|entry| attachment(&target.agent_id, entry, false))
    }

    pub(crate) async fn recover_after_work(
        &self,
        attachment: &LiveAgentAttachment,
        next_fence: u64,
    ) {
        let handler = {
            let state = self.lock();
            let lost = !state.entries.contains_key(&attachment.agent_id)
                && !state.staged.contains_key(&attachment.agent_id)
                && state
                    .watermarks
                    .get(&attachment.agent_id)
                    .is_some_and(|watermark| {
                        watermark.fenced
                            && watermark.runtime_generation == attachment.runtime_generation
                            && watermark.authority_fence == attachment.authority_fence
                    });
            lost.then(|| self.loss_handler.get().cloned()).flatten()
        };
        if let Some(handler) = handler {
            handler
                .publication_lost(attachment.identity(), next_fence)
                .await;
        }
    }

    pub(crate) fn publish_and_activate(
        &self,
        attachment: &LiveAgentAttachment,
    ) -> Result<(), LiveAgentRegistryError> {
        let mut state = self.lock();
        validate_authority(
            &state,
            &attachment.agent_id,
            attachment.runtime_generation,
            attachment.authority_fence,
        )?;
        Self::publish_locked(&mut state, attachment)
    }

    // formal: blocked — Astra, local recorder activation. Recheck the task and writer before reusing the same published nonce; staged activation still publishes only its own entry. | sandbox::live_agents::capacity::tests::closed_input_is_not_usable_while_the_recorder_lives
    pub(super) fn publish_locked(
        state: &mut RegistryState,
        attachment: &LiveAgentAttachment,
    ) -> Result<(), LiveAgentRegistryError> {
        if let Some(entry) = exact_entry(&state.entries, attachment) {
            return can_reuse_recording(
                true,
                true,
                !entry.task.is_finished(),
                !entry.input.input.is_closed(),
            )
            .then_some(())
            .ok_or(LiveAgentRegistryError::NotAttached);
        }
        if exact_entry(&state.staged, attachment).is_none() {
            return Err(LiveAgentRegistryError::NotAttached);
        }
        let mut entry = state
            .staged
            .remove(&attachment.agent_id)
            .ok_or(LiveAgentRegistryError::NotAttached)?;
        let AttachmentInput { input, activation } = &mut entry.input;
        if input.is_closed() || entry.task.is_finished() {
            entry.task.abort();
            return Err(LiveAgentRegistryError::NotAttached);
        }
        if let Some(activation) = activation.take() {
            if activation.send(attachment.identity()).is_err() {
                entry.task.abort();
                return Err(LiveAgentRegistryError::NotAttached);
            }
        }
        entry.published = true;
        if let Some(replaced) = state.entries.insert(attachment.agent_id.clone(), entry) {
            replaced.task.abort();
        }
        Ok(())
    }
}
