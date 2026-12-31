use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use layer2_core::sandbox::{
    AgentRuntimeConnection, AgentRuntimeError, AgentRuntimeRegistry, AgentRuntimeTarget,
    AgentUpdateRecorder,
};
use layer2_core::{AgentId, RuntimeCapabilities};
use layer3_adapter::{ConversationInputSender, ConversationUpdate};
use tokio::sync::{mpsc, oneshot};
use tokio::task::AbortHandle;

mod authority;
use authority::{fence_authority, validate_authority, AuthorityWatermark};
mod budget;
#[cfg(test)]
mod capacity_tests;
use cma_conversation_service::ownership;
use layer2_core::agent_ownership::{Authority, OwnershipCoordinator, OwnershipToken};
mod publication_port;
#[path = "live_agents/recovery_port.rs"]
mod recovery;
#[cfg(test)]
mod recovery_output_tests;
mod updates;
pub(crate) use recovery::{
    DurableAgentConnectionLossHandler, LiveAgentAttachmentIdentity, LiveAgentConnectionLossHandler,
    OnDemandAttachments,
};
#[cfg(not(test))]
use updates::spawn_update_task;
pub(super) use updates::RetainedOutput;
#[cfg(test)]
pub(crate) use updates::{record_update as record_update_for_test, spawn_update_task};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum LiveAgentRegistryError {
    #[error("a newer runtime generation is already attached")]
    StaleGeneration,
    #[error("the runtime generation is bound to another conversation")]
    ConversationMismatch,
    #[error("the live attachment is no longer registered")]
    NotAttached,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LiveAgentTarget {
    pub agent_id: AgentId,
    pub conversation_id: String,
    pub runtime_generation: u64,
}

#[cfg(test)]
#[derive(Clone)]
pub(crate) struct LiveAgentConnection {
    pub capabilities: RuntimeCapabilities,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LiveAgentAttachment {
    agent_id: AgentId,
    conversation_id: String,
    runtime_generation: u64,
    authority_fence: u64,
    nonce: u64,
    inserted: bool,
}

struct RegistryEntry {
    manager_authority: Option<Arc<layer2_core::agent_ownership::Authority>>,
    conversation_id: String,
    runtime_generation: u64,
    authority_fence: u64,
    capabilities: RuntimeCapabilities,
    input: AttachmentInput,
    published: bool,
    nonce: u64,
    task: AbortHandle,
}

struct AttachmentInput {
    input: ConversationInputSender,
    activation: Option<oneshot::Sender<LiveAgentAttachmentIdentity>>,
}

impl AttachmentInput {
    fn sender(&self) -> Option<&ConversationInputSender> {
        (!self.input.is_closed()).then_some(&self.input)
    }
}

#[derive(Default)]
struct RegistryState {
    entries: HashMap<AgentId, RegistryEntry>,
    staged: HashMap<AgentId, RegistryEntry>,
    watermarks: HashMap<AgentId, AuthorityWatermark>,
}

#[derive(Default)]
pub(crate) struct LiveAgentRegistry {
    ownership: OnceLock<Arc<layer2_core::agent_ownership::OwnershipCoordinator>>,
    state: Mutex<RegistryState>,
    verified_attachment_locks: Mutex<HashMap<AgentId, Weak<tokio::sync::Mutex<()>>>>,
    next_nonce: AtomicU64,
    loss_handler: OnceLock<Arc<dyn LiveAgentConnectionLossHandler>>,
    #[cfg(test)]
    pub(crate) before_missing_attachment:
        Mutex<Option<(oneshot::Sender<()>, oneshot::Receiver<()>)>>,
}

impl LiveAgentRegistry {
    pub(crate) fn owned_target_is_recording(
        &self,
        target: &LiveAgentTarget,
        token: &OwnershipToken,
    ) -> bool {
        let state = self.lock();
        ownership::owned_target_is_recording(
            &target.conversation_id,
            target.runtime_generation,
            token,
            state.entries.get(&target.agent_id).map(|entry| {
                (
                    entry.conversation_id.as_str(),
                    entry.runtime_generation,
                    entry.published,
                    &entry.task,
                    entry.manager_authority.as_deref(),
                )
            }),
        )
    }

    pub(crate) fn install_ownership(&self, coordinator: Arc<OwnershipCoordinator>) {
        let _ = self.ownership.set(coordinator);
    }

    fn attachment_owner(
        &self,
        id: &AgentId,
    ) -> Result<Option<Arc<Authority>>, LiveAgentRegistryError> {
        ownership::attachment_owner(self.ownership.get().map(Arc::as_ref), id)
            .map_err(|_| LiveAgentRegistryError::StaleGeneration)
    }

    pub(crate) fn detach_owner(&self, token: &OwnershipToken) {
        let mut state = self.lock();
        let RegistryState {
            entries, staged, ..
        } = &mut *state;
        ownership::detach_owner(
            entries,
            staged,
            token,
            |entry| entry.manager_authority.as_deref(),
            |entry| entry.task.abort(),
        );
    }

    /// Read the live registry under one guard. This observation does not publish an attachment.
    pub(crate) fn recovery_attachment_is_active(
        &self,
        target: &LiveAgentTarget,
        authority_fence: u64,
    ) -> bool {
        cma_conversation_service::capacity::recovery_attachment_is_active(
            &target.conversation_id,
            target.runtime_generation,
            authority_fence,
            || self.lock(),
            |state| {
                state.watermarks.get(&target.agent_id).map(|watermark| {
                    (
                        watermark.runtime_generation,
                        watermark.authority_fence,
                        watermark.fenced,
                    )
                })
            },
            |state| {
                state.entries.get(&target.agent_id).map(|entry| {
                    (
                        entry.conversation_id.as_str(),
                        entry.runtime_generation,
                        entry.authority_fence,
                        entry.published,
                        &entry.task,
                    )
                })
            },
        )
    }

    /// Serialize receiver replacement and publication for each Agent across workers.
    pub(crate) async fn lock_verified_attachment(
        &self,
        id: &AgentId,
    ) -> tokio::sync::OwnedMutexGuard<()> {
        let lock = {
            let mut locks = self
                .verified_attachment_locks
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if locks.len() >= 64 {
                locks.retain(|_, lock| lock.strong_count() > 0);
            }
            match locks.get(id).and_then(Weak::upgrade) {
                Some(lock) => lock,
                None => {
                    let lock = Arc::new(tokio::sync::Mutex::new(()));
                    locks.insert(id.clone(), Arc::downgrade(&lock));
                    lock
                }
            }
        };
        lock.lock_owned().await
    }

    #[cfg(test)]
    pub(crate) fn resolve(&self, target: &LiveAgentTarget) -> Option<LiveAgentConnection> {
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

    pub(crate) fn target_is_attached(&self, target: &LiveAgentTarget) -> bool {
        target_matches_published(&self.lock().entries, target)
    }

    pub(crate) fn has_published_entry(&self, agent_id: &AgentId) -> bool {
        self.lock().entries.get(agent_id).is_some_and(|entry| {
            entry.published
                && entry.input.sender().is_some()
                && entry
                    .manager_authority
                    .as_ref()
                    .is_none_or(|owner| owner.is_current())
        })
    }

    #[cfg(test)]
    pub(crate) fn target_is_staged(&self, target: &LiveAgentTarget) -> bool {
        target_matches(&self.lock().staged, target)
    }

    pub(crate) fn rollback(&self, attachment: &LiveAgentAttachment) {
        if attachment.inserted {
            let mut state = self.lock();
            let matches = exact_entry(&state.staged, attachment).is_some();
            if matches {
                if let Some(entry) = state.staged.remove(&attachment.agent_id) {
                    entry.task.abort();
                }
            }
        }
    }

    pub(crate) fn fence(
        &self,
        agent_id: &AgentId,
        runtime_generation: Option<u64>,
        authority_fence: u64,
    ) {
        let mut state = self.lock();
        let generation = runtime_generation.unwrap_or_else(|| {
            state
                .watermarks
                .get(agent_id)
                .map_or(0, |watermark| watermark.runtime_generation)
        });
        if !fence_authority(&mut state, agent_id, generation, authority_fence) {
            return;
        }
        remove_fenced_entry(
            &mut state.entries,
            agent_id,
            runtime_generation,
            authority_fence,
        );
        remove_fenced_entry(
            &mut state.staged,
            agent_id,
            runtime_generation,
            authority_fence,
        );
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, RegistryState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl LiveAgentRegistry {
    fn resolve_target(
        &self,
        target: &AgentRuntimeTarget,
        owner: Option<&layer2_core::agent_ownership::OwnershipToken>,
    ) -> Result<AgentRuntimeConnection, AgentRuntimeError> {
        let state = self.lock();
        let entry = state
            .entries
            .get(&target.agent_id)
            .ok_or(AgentRuntimeError::NotFound)?;
        if entry.runtime_generation != target.runtime_generation
            || owner.is_some_and(|token| {
                let retained = entry.manager_authority.as_ref().map(|bound| &bound.token);
                !ownership::exact_ownership_token(token, retained) || entry.task.is_finished()
            })
        {
            return Err(AgentRuntimeError::StaleGeneration);
        }
        if !cma_conversation_service::live_recovery_selection::published_connection_identity(
            &target.conversation_id,
            &entry.conversation_id,
            entry.published,
        ) {
            return Err(AgentRuntimeError::NotFound);
        }
        if entry
            .manager_authority
            .as_ref()
            .is_some_and(|owner| !owner.is_current())
        {
            return Err(AgentRuntimeError::StaleGeneration);
        }
        Ok(AgentRuntimeConnection {
            capabilities: entry.capabilities.clone(),
            input: entry
                .input
                .sender()
                .ok_or(AgentRuntimeError::NotFound)?
                .clone(),
        })
    }
}

#[async_trait::async_trait]
impl AgentRuntimeRegistry for LiveAgentRegistry {
    async fn resolve(
        &self,
        target: &AgentRuntimeTarget,
    ) -> Result<AgentRuntimeConnection, AgentRuntimeError> {
        self.resolve_target(target, None)
    }

    async fn resolve_for_settings(
        &self,
        target: &AgentRuntimeTarget,
    ) -> Result<AgentRuntimeConnection, AgentRuntimeError> {
        let owner = self
            .attachment_owner(&target.agent_id)
            .map_err(|_| AgentRuntimeError::StaleGeneration)?;
        let Some(owner) = owner else {
            return self.resolve_target(target, None);
        };
        match self.resolve_target(target, Some(&owner.token)) {
            Err(AgentRuntimeError::NotFound) => {}
            result => return result,
        }
        let handler = self.loss_handler.get().ok_or(AgentRuntimeError::NotFound)?;
        let until = owner
            .established_deadline()
            .ok_or(AgentRuntimeError::StaleGeneration)?;
        tokio::time::timeout_at(
            until,
            handler.await_missing_attachment(target, self, &owner.token),
        )
        .await
        .map_err(|_| AgentRuntimeError::NotFound)?;
        self.resolve_target(target, Some(&owner.token))
    }

    async fn request_reconnect(
        &self,
        target: &AgentRuntimeTarget,
    ) -> Result<(), AgentRuntimeError> {
        self.reconnect_target(target, None).await
    }

    async fn reconnect_settings_writer(
        &self,
        target: &AgentRuntimeTarget,
        writer: &ConversationInputSender,
    ) -> Result<(), AgentRuntimeError> {
        self.reconnect_target(target, Some(writer)).await
    }

    async fn recover_missing_attachment(&self, target: &AgentRuntimeTarget) {
        self.recover_unresolved(target).await;
    }

    async fn fence(
        &self,
        agent_id: &AgentId,
        authority_fence: u64,
    ) -> Result<(), AgentRuntimeError> {
        if authority_fence == 0 {
            return Err(AgentRuntimeError::StaleGeneration);
        }
        LiveAgentRegistry::fence(self, agent_id, None, authority_fence);
        Ok(())
    }
}

impl RegistryEntry {
    fn recovery_identity(&self) -> cma_conversation_service::live_recovery_selection::AttachmentIdentity<'_> {
        cma_conversation_service::live_recovery_selection::AttachmentIdentity {
            conversation: &self.conversation_id,
            generation: self.runtime_generation,
            fence: self.authority_fence,
            nonce: self.nonce,
        }
    }
}

fn exact_entry<'a>(
    entries: &'a HashMap<AgentId, RegistryEntry>,
    attachment: &LiveAgentAttachment,
) -> Option<&'a RegistryEntry> {
    use cma_conversation_service::live_recovery_selection::{
        live_recovery_attachment, AttachmentIdentity, AttachmentSlot,
    };

    let expected = AttachmentIdentity {
        conversation: &attachment.conversation_id,
        generation: attachment.runtime_generation,
        fence: attachment.authority_fence,
        nonce: attachment.nonce,
    };
    entries
        .get(&attachment.agent_id)
        .filter(|entry| live_recovery_attachment(expected, entry.recovery_identity(), AttachmentSlot::Receipt))
}

fn validate_replacement(
    existing: &RegistryEntry,
    conversation_id: &str,
    runtime_generation: u64,
    authority_fence: u64,
) -> Result<(), LiveAgentRegistryError> {
    use cma_conversation_service::live_recovery_selection::{registry_replacement, RegistryReplacement};

    match registry_replacement(
        (conversation_id, runtime_generation, authority_fence),
        (&existing.conversation_id, existing.runtime_generation, existing.authority_fence),
    ) {
        RegistryReplacement::Stale => Err(LiveAgentRegistryError::StaleGeneration),
        RegistryReplacement::ConversationMismatch => Err(LiveAgentRegistryError::ConversationMismatch),
        RegistryReplacement::Allowed => Ok(()),
    }
}

fn exact_authority(entry: &RegistryEntry, runtime_generation: u64, authority_fence: u64) -> bool {
    entry.runtime_generation == runtime_generation && entry.authority_fence == authority_fence
}

fn attachment(agent_id: &AgentId, entry: &RegistryEntry, inserted: bool) -> LiveAgentAttachment {
    LiveAgentAttachment {
        agent_id: agent_id.clone(),
        conversation_id: entry.conversation_id.clone(),
        runtime_generation: entry.runtime_generation,
        authority_fence: entry.authority_fence,
        nonce: entry.nonce,
        inserted,
    }
}

fn target_matches_published(
    entries: &HashMap<AgentId, RegistryEntry>,
    target: &LiveAgentTarget,
) -> bool {
    entries.get(&target.agent_id).is_some_and(|entry| {
        let writer = entry.published && entry.input.sender().is_some();
        cma_conversation_service::live_recovery_selection::published_target_available(
            (&target.conversation_id, target.runtime_generation),
            (&entry.conversation_id, entry.runtime_generation),
            entry.published,
            writer,
        ) && entry.manager_authority.as_ref().is_none_or(|owner| owner.is_current())
    })
}

#[cfg(test)]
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

fn remove_fenced_entry(
    entries: &mut HashMap<AgentId, RegistryEntry>,
    agent_id: &AgentId,
    runtime_generation: Option<u64>,
    authority_fence: u64,
) {
    let should_remove = entries.get(agent_id).is_some_and(|entry| {
        cma_conversation_service::live_recovery_selection::registry_remove_fenced(
            (entry.runtime_generation, entry.authority_fence),
            runtime_generation,
            authority_fence,
        )
    });
    if should_remove {
        if let Some(entry) = entries.remove(agent_id) {
            entry.task.abort();
        }
    }
}
