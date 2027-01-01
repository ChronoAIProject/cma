use super::*;
use crate::live_publication::{self, PublicationState};

impl<Host: RegistryHost> LiveAgentRegistry<Host> {
    /// EOF can finish while the durable step is still PublishConnection. Recheck
    /// after its commit, when recovery can no longer be mistaken for pending work.
    // formal: core — Submit the checked next fence to the original loss recovery. | operation_commit::rules::operation_last_sequence
    pub async fn recover_lost_publication(&self, attachment: &LiveAgentAttachment) {
        live_publication::recover_lost_publication(attachment.authority_fence, |next_fence| {
            self.recover_after_work(attachment, next_fence)
        })
        .await;
    }

    // formal: core — Return a receipt for the same published entry after its exact runtime and owner checks. | live_registry_rules::registry_target_available
    pub fn published_attachment(&self, target: &LiveAgentTarget) -> Option<LiveAgentAttachment> {
        let state = self.lock();
        if !target_matches_published(&state.entries, target) {
            return None;
        }
        state
            .entries
            .get(&target.agent_id)
            .map(|entry| attachment(&target.agent_id, entry, false))
    }

    // formal: core — Read the installed handler only for the exact lost publication under the guard. | live_recovery_selection::publication_lost
    pub async fn recover_after_work(&self, attachment: &LiveAgentAttachment, next_fence: u64) {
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

    // formal: core — Qualify the actual watermark and publish the exact staged attachment under the original lock. | live_recovery_selection::registry_authority_admitted
    pub fn publish_and_activate(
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

    // formal: core — Translate the existing checked publication result to the exact registry refusal. | live_recovery_selection::staged_publication_ready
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

    // formal: core — Observe the original input only on the exact published receipt. | live_recovery_selection::live_recovery_attachment
    fn published_writer_open(&self, attachment: &Self::Attachment) -> Option<bool> {
        exact_entry(&self.entries, attachment).map(|entry| entry.input.sender().is_some())
    }

    // formal: core — Remove the same staged entry after the exact receipt comparison. | live_recovery_selection::live_recovery_attachment
    fn take_exact_staged(&mut self, attachment: &Self::Attachment) -> Option<Self::Entry> {
        exact_entry(&self.staged, attachment)?;
        self.staged.remove(&attachment.agent_id)
    }

    // formal: no decision — Project the native input closure observation.
    fn input_closed(entry: &Self::Entry) -> bool {
        entry.input.input.is_closed()
    }

    // formal: no decision — Project the native task completion observation.
    fn task_finished(entry: &Self::Entry) -> bool {
        entry.task.is_finished()
    }

    // formal: no decision — Take the original activation channel from the selected entry.
    fn take_activation(entry: &mut Self::Entry) -> Option<Self::Activation> {
        entry.input.activation.take()
    }

    // formal: no decision — Send the exact selected attachment identity through the original channel.
    fn activate(
        activation: Self::Activation,
        attachment: &Self::Attachment,
    ) -> Result<(), Self::ActivationError> {
        activation.send(attachment.identity())
    }

    // formal: no decision — Publish the selected entry and return the previous entry for the same Agent.
    fn insert_published(
        &mut self,
        attachment: &Self::Attachment,
        mut entry: Self::Entry,
    ) -> Option<Self::Entry> {
        entry.published = true;
        self.entries.insert(attachment.agent_id.clone(), entry)
    }

    // formal: no decision — Abort the selected native recording task.
    fn abort(entry: Self::Entry) {
        entry.task.abort();
    }
}
