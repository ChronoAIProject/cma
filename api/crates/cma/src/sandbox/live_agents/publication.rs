use super::*;
use cma_conversation_service::live_recovery_selection::{
    existing_publication, publication_lost, staged_publication_ready, ExistingPublication,
};
use cma_conversation_service::operation_commit::rules::operation_last_sequence;

impl LiveAgentRegistry {
    /// EOF can finish while the durable step is still PublishConnection. Recheck
    /// after its commit, when recovery can no longer be mistaken for pending work.
    pub(crate) async fn recover_lost_publication(&self, attachment: &LiveAgentAttachment) {
        if let Some(next_fence) = operation_last_sequence(attachment.authority_fence, 1) {
            self.recover_after_work(attachment, next_fence).await;
        }
    }

    pub(crate) fn published_attachment(
        &self,
        target: &LiveAgentTarget,
    ) -> Option<LiveAgentAttachment> {
        let state = self.lock();
        if !target_matches_published(&state.entries, target) {
            return None;
        }
        state
            .entries
            .get(&target.agent_id)
            .map(|entry| attachment(&target.agent_id, entry, false))
    }

    pub(crate) async fn recover_after_work(
        &self,
        attachment: &LiveAgentAttachment,
        next_fence: u64,
    ) {
        let handler = {
            let state = self.lock();
            let published = state.entries.contains_key(&attachment.agent_id);
            let staged = state.staged.contains_key(&attachment.agent_id);
            let watermark = state.watermarks.get(&attachment.agent_id).map(|watermark| {
                (watermark.runtime_generation, watermark.authority_fence, watermark.fenced)
            });
            let lost = publication_lost(
                published,
                staged,
                (attachment.runtime_generation, attachment.authority_fence),
                watermark,
            );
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

    pub(super) fn publish_locked(
        state: &mut RegistryState,
        attachment: &LiveAgentAttachment,
    ) -> Result<(), LiveAgentRegistryError> {
        let writer_open =
            exact_entry(&state.entries, attachment).map(|entry| entry.input.sender().is_some());
        match existing_publication(writer_open) {
            ExistingPublication::Active => return Ok(()),
            ExistingPublication::Closed => return Err(LiveAgentRegistryError::NotAttached),
            ExistingPublication::InspectStaged => {}
        }
        if exact_entry(&state.staged, attachment).is_none() {
            return Err(LiveAgentRegistryError::NotAttached);
        }
        let mut entry = state
            .staged
            .remove(&attachment.agent_id)
            .ok_or(LiveAgentRegistryError::NotAttached)?;
        let AttachmentInput { input, activation } = &mut entry.input;
        let input_closed = input.is_closed();
        let task_finished = (!input_closed).then(|| entry.task.is_finished());
        if !staged_publication_ready(input_closed, task_finished) {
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
