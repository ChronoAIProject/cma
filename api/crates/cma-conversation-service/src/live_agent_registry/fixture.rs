//! Simulation operations available to the application's test host.

use super::authority::accept_authority;
use super::*;

pub trait RegistryFixtureHost: RegistryHost {
    fn spawn_observed(
        registry: Weak<LiveAgentRegistry<Self>>,
        activated: oneshot::Receiver<LiveAgentAttachmentIdentity>,
        updates: mpsc::Receiver<ConversationUpdate>,
        recorder: Arc<dyn AgentUpdateRecorder>,
    ) -> (AbortHandle, oneshot::Receiver<()>);
}

#[derive(Clone)]
pub struct LiveAgentConnection {
    pub capabilities: RuntimeCapabilities,
}

impl<Host: RegistryFixtureHost> LiveAgentRegistry<Host> {
    pub fn resolve(&self, target: &LiveAgentTarget) -> Option<LiveAgentConnection> {
        self.lock().entries.get(&target.agent_id).and_then(|entry| {
            (entry.published
                && entry.input.sender().is_some()
                && entry.conversation_id == target.conversation_id
                && entry.runtime_generation == target.runtime_generation)
                .then(|| LiveAgentConnection {
                    capabilities: entry.capabilities.clone(),
                })
        })
    }
    pub fn target_is_staged(&self, target: &LiveAgentTarget) -> bool {
        target_matches(&self.lock().staged, target)
    }

    pub fn published_target_is_attached(&self, target: &LiveAgentTarget) -> bool {
        self.target_is_attached(target)
    }

    pub fn staged_attachment(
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

    pub fn begin_recovery(
        self: &Arc<Self>,
        target: &LiveAgentTarget,
        fence: u64,
        capabilities: RuntimeCapabilities,
        updates: mpsc::Receiver<ConversationUpdate>,
        recorder: Arc<dyn AgentUpdateRecorder>,
    ) -> Result<RecoveryOutput<Host>, LiveAgentRegistryError> {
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
            Host::spawn_observed(Arc::downgrade(self), activated, updates, recorder);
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

pub struct RecoveryOutput<Host: RegistryFixtureHost> {
    registry: Arc<LiveAgentRegistry<Host>>,
    attachment: LiveAgentAttachment,
    stopped: oneshot::Receiver<()>,
    armed: bool,
}

impl<Host: RegistryFixtureHost> RecoveryOutput<Host> {
    pub async fn stopped(&mut self) {
        let _ = (&mut self.stopped).await;
    }

    pub fn finish(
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

impl<Host: RegistryFixtureHost> Drop for RecoveryOutput<Host> {
    fn drop(&mut self) {
        if self.armed {
            self.registry.rollback(&self.attachment);
        }
    }
}

fn validate_replacement(
    existing: &RegistryEntry,
    conversation_id: &str,
    runtime_generation: u64,
    authority_fence: u64,
) -> Result<(), LiveAgentRegistryError> {
    crate::live_authority::validate_replacement(
        (conversation_id, runtime_generation, authority_fence),
        (
            &existing.conversation_id,
            existing.runtime_generation,
            existing.authority_fence,
        ),
    )
}

fn exact_authority(entry: &RegistryEntry, runtime_generation: u64, authority_fence: u64) -> bool {
    entry.runtime_generation == runtime_generation && entry.authority_fence == authority_fence
}

fn target_matches(entries: &HashMap<AgentId, RegistryEntry>, target: &LiveAgentTarget) -> bool {
    entries.get(&target.agent_id).is_some_and(|entry| {
        entry.conversation_id == target.conversation_id
            && entry.runtime_generation == target.runtime_generation
            && entry
                .manager_authority
                .as_ref()
                .is_none_or(|owner| owner.is_current())
    })
}

impl<Host: RegistryFixtureHost> LiveAgentRegistry<Host> {
    pub fn fixture_host(&self) -> &Host {
        &self.host
    }

    pub fn fixture_mark_fenced(&self, agent: &AgentId) {
        self.lock().watermarks.get_mut(agent).unwrap().fenced = true;
    }

    pub fn fixture_published_task(&self, agent: &AgentId) -> AbortHandle {
        self.lock().entries.get(agent).unwrap().task.clone()
    }

    pub fn fixture_remove_published(&self, agent: &AgentId) {
        self.lock().entries.remove(agent);
    }

    pub fn fixture_abort_staged(&self, agent: &AgentId) {
        self.lock().staged[agent].task.abort();
    }

    pub fn fixture_insert_published(
        &self,
        attachment: &LiveAgentAttachmentIdentity,
        input: ConversationInputSender,
        task: AbortHandle,
    ) {
        self.lock().entries.insert(
            attachment.agent_id.clone(),
            RegistryEntry {
                manager_authority: None,
                conversation_id: attachment.conversation_id.clone(),
                runtime_generation: attachment.runtime_generation,
                authority_fence: attachment.authority_fence,
                capabilities: RuntimeCapabilities::default(),
                input: AttachmentInput {
                    input,
                    activation: None,
                },
                published: true,
                nonce: attachment.nonce,
                task,
            },
        );
    }

    pub fn fixture_advance_nonce(&self, agent: &AgentId) {
        self.lock().entries.get_mut(agent).unwrap().nonce += 1;
    }
}
