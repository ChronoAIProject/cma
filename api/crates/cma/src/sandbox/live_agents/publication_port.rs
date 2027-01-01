use super::*;
use cma_conversation_service::live_publication::{self, PublicationState};

impl LiveAgentRegistry {
    /// EOF can finish while the durable step is still PublishConnection. Recheck
    /// after its commit, when recovery can no longer be mistaken for pending work.
    pub(crate) async fn recover_lost_publication(&self, attachment: &LiveAgentAttachment) {
        live_publication::recover_lost_publication(attachment.authority_fence, |next_fence| {
            self.recover_after_work(attachment, next_fence)
        })
        .await;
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
                (
                    watermark.runtime_generation,
                    watermark.authority_fence,
                    watermark.fenced,
                )
            });
            live_publication::loss_handler(
                published,
                staged,
                (attachment.runtime_generation, attachment.authority_fence),
                watermark,
                || self.loss_handler.get().cloned(),
            )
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
        live_publication::publish(state, attachment)
            .then_some(())
            .ok_or(LiveAgentRegistryError::NotAttached)
    }
}

impl PublicationState for RegistryState {
    type Attachment = LiveAgentAttachment;
    type Entry = RegistryEntry;
    type Activation = oneshot::Sender<LiveAgentAttachmentIdentity>;
    type ActivationError = LiveAgentAttachmentIdentity;

    fn published_writer_open(&self, attachment: &Self::Attachment) -> Option<bool> {
        exact_entry(&self.entries, attachment).map(|entry| entry.input.sender().is_some())
    }

    fn take_exact_staged(&mut self, attachment: &Self::Attachment) -> Option<Self::Entry> {
        exact_entry(&self.staged, attachment)?;
        self.staged.remove(&attachment.agent_id)
    }

    fn input_closed(entry: &Self::Entry) -> bool {
        entry.input.input.is_closed()
    }

    fn task_finished(entry: &Self::Entry) -> bool {
        entry.task.is_finished()
    }

    fn take_activation(entry: &mut Self::Entry) -> Option<Self::Activation> {
        entry.input.activation.take()
    }

    fn activate(
        activation: Self::Activation,
        attachment: &Self::Attachment,
    ) -> Result<(), Self::ActivationError> {
        activation.send(attachment.identity())
    }

    fn insert_published(
        &mut self,
        attachment: &Self::Attachment,
        mut entry: Self::Entry,
    ) -> Option<Self::Entry> {
        entry.published = true;
        self.entries.insert(attachment.agent_id.clone(), entry)
    }

    fn abort(entry: Self::Entry) {
        entry.task.abort();
    }
}
