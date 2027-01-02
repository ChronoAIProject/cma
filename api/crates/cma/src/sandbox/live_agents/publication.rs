use super::*;
use cma_operation_runner::fenced_timeout::start_agent_publication::{
    registry_activation, registry_publication, registry_published_read, RegistryActivation,
    RegistryPublication, RegistryPublishedRead,
};

impl LiveAgentRegistry {
    /// EOF can finish while the durable step is still PublishConnection. Recheck
    /// after its commit, when recovery can no longer be mistaken for pending work.
    pub(crate) async fn recover_lost_publication(&self, attachment: &LiveAgentAttachment) {
        if let Some(next_fence) = attachment.authority_fence.checked_add(1) {
            self.recover_after_work(attachment, next_fence).await;
        }
    }

    // formal: no decision — Supply the indexed publication fields and live ownership to cma_operation_runner::fenced_timeout::start_agent_publication::registry_published_read. | sandbox::live_agents::capacity::tests::published_attachment_binds_the_exact_conversation_and_generation
    pub(crate) fn published_attachment(
        &self,
        target: &LiveAgentTarget,
    ) -> Option<LiveAgentAttachment> {
        let state = self.lock();
        let entry = state.entries.get(&target.agent_id);
        let expected = (target.conversation_id.as_str(), target.runtime_generation);
        let observed = entry.map(|entry| {
            (
                entry.conversation_id.as_str(),
                entry.runtime_generation,
                entry.published,
                entry.manager_authority.is_some(),
            )
        });
        let mut current = None;
        loop {
            match registry_published_read(expected, observed, current) {
                RegistryPublishedRead::Accept => {
                    return entry.map(|entry| attachment(&target.agent_id, entry, false));
                }
                RegistryPublishedRead::Refuse => return None,
                RegistryPublishedRead::ReadOwner => {
                    current = entry
                        .and_then(|entry| entry.manager_authority.as_ref())
                        .map(|owner| owner.is_current());
                }
            }
        }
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

    // formal: core — Execute exact published/staged selection and activation from cma_operation_runner::fenced_timeout::start_agent_publication::registry_publication and registry_activation. | sandbox::live_agents::recovery_output_tests::stopped_recorder_cannot_publish_its_staged_attachment
    pub(super) fn publish_locked(
        state: &mut RegistryState,
        attachment: &LiveAgentAttachment,
    ) -> Result<(), LiveAgentRegistryError> {
        let published = exact_entry(&state.entries, attachment)
            .map(|entry| (!entry.task.is_finished(), !entry.input.input.is_closed()));
        let mut staged = None;
        loop {
            match registry_publication(published, staged) {
                RegistryPublication::AlreadyPublished => return Ok(()),
                RegistryPublication::NotAttached => {
                    return Err(LiveAgentRegistryError::NotAttached)
                }
                RegistryPublication::ReadStaged => {
                    staged = Some(exact_entry(&state.staged, attachment).is_some());
                }
                RegistryPublication::RemoveStaged => break,
            }
        }
        let mut entry = state
            .staged
            .remove(&attachment.agent_id)
            .ok_or(LiveAgentRegistryError::NotAttached)?;
        let AttachmentInput { input, activation } = &mut entry.input;
        let sender_open = !input.is_closed();
        let (mut running, mut channel) = (None, None);
        let mut signal = None;
        loop {
            match registry_activation(sender_open, running, channel) {
                RegistryActivation::ReadTask => running = Some(!entry.task.is_finished()),
                RegistryActivation::TakeActivation => {
                    signal = activation.take();
                    channel = Some(signal.as_ref().map(|_| None));
                }
                RegistryActivation::SendActivation => {
                    let activation = signal.take().expect("activation observed before sending");
                    channel = Some(Some(Some(activation.send(attachment.identity()).is_ok())));
                }
                RegistryActivation::Install => break,
                RegistryActivation::Abort => {
                    entry.task.abort();
                    return Err(LiveAgentRegistryError::NotAttached);
                }
            }
        }
        entry.published = true;
        if let Some(replaced) = state.entries.insert(attachment.agent_id.clone(), entry) {
            replaced.task.abort();
        }
        Ok(())
    }
}
