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
mod capacity;
mod input_rule;
pub(crate) use input_rule::{
    active_control_handoff, control_command_eligible, initial_control_attachment_matches,
    retained_control_progress, scoped_owner_applies, ControlApprovalLocator, ControlHandoffKind,
};
pub(super) use input_rule::{InputStatus, RetainedInputAction};
mod ownership;
mod publication;
mod recovery;
#[cfg(test)]
mod recovery_output_tests;
mod unclear_sends;
mod updates;
pub(crate) use recovery::{
    DurableAgentConnectionLossHandler, LiveAgentAttachmentIdentity, LiveAgentConnectionLossHandler,
    OnDemandAttachments,
};
pub(super) use unclear_sends::UnclearSends;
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

pub(crate) use layer2_core::sandbox::AgentRuntimeTarget as LiveAgentTarget;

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
    pub(super) unclear_sends: UnclearSends,
    #[cfg(test)]
    pub(crate) before_missing_attachment:
        Mutex<Option<(oneshot::Sender<()>, oneshot::Receiver<()>)>>,
    #[cfg(test)]
    pub(crate) before_control_handoff:
        Mutex<Option<(oneshot::Sender<()>, oneshot::Receiver<()>)>>,
}

impl LiveAgentRegistry {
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
        self.resolve_target(target, None)
            .ok()
            .map(|connection| LiveAgentConnection {
                capabilities: connection.capabilities,
            })
    }

    // formal: core — Observe the normal input eligibility result for this exact target. | sandbox::live_agents::input_rule::usable_input
    pub(crate) fn target_is_attached(&self, target: &LiveAgentTarget) -> bool {
        matches!(self.input_status(target, None, None), InputStatus::Usable)
    }

    // formal: blocked — Astra, local registry observation. Wake ownership discovery if the indexed published attachment has no usable input. | sandbox::live_agents::capacity::tests::closed_input_is_not_usable_while_the_recorder_lives
    pub(crate) fn has_published_entry(&self, agent_id: &AgentId) -> bool {
        let state = self.lock();
        state.entries.get(agent_id).is_some_and(|entry| {
            matches!(
                entry.input_status(
                    &entry.conversation_id,
                    entry.runtime_generation,
                    None,
                    None,
                    None
                ),
                InputStatus::Usable
            )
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
    // formal: blocked — Astra, Layer 3 input lifecycle. Pass the exact entry to sandbox::live_agents::input_rule::usable_input and translate its result to the runtime resolver. | sandbox::live_agents::capacity::tests::closed_input_is_not_usable_while_the_recorder_lives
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
        match entry.input_status(
            &target.conversation_id,
            target.runtime_generation,
            owner,
            None,
            None,
        ) {
            InputStatus::Usable => Ok(AgentRuntimeConnection {
                capabilities: entry.capabilities.clone(),
                input: entry.input.input.clone(),
            }),
            InputStatus::WrongGeneration | InputStatus::WrongOwner | InputStatus::ExpiredOwner => {
                Err(AgentRuntimeError::StaleGeneration)
            }
            InputStatus::RecorderEnded if owner.is_some() => {
                Err(AgentRuntimeError::StaleGeneration)
            }
            _ => Err(AgentRuntimeError::NotFound),
        }
    }
}

#[async_trait::async_trait]
impl AgentRuntimeRegistry for LiveAgentRegistry {
    // formal: no decision — Pass the configured registry and task-local Agent to cma_operation_runner::fenced_timeout::start_agent_registry::registry_owner_for_target before the exact input lookup.
    async fn resolve(
        &self,
        target: &AgentRuntimeTarget,
    ) -> Result<AgentRuntimeConnection, AgentRuntimeError> {
        let configured = self.ownership.get();
        let authority =
            configured.and_then(|_| layer2_core::agent_ownership::execution_authority());
        let owner =
            cma_operation_runner::fenced_timeout::start_agent_registry::registry_owner_for_target(
                configured.is_some(),
                target.agent_id.as_str(),
                authority
                    .as_ref()
                    .map(|scope| (scope.token.agent_id.as_str(), &scope.token)),
            );
        self.resolve_target(target, owner)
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

    // formal: no decision — Keep the hint for the worker that can ask the runtime.
    fn report_unclear_send(&self, agent_id: &AgentId) {
        self.unclear_sends.report(agent_id);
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

// formal: no decision — Project the indexed record and receipt for cma_operation_runner::fenced_timeout::start_agent_registry::registry_attachment_matches.
fn exact_entry<'a>(
    entries: &'a HashMap<AgentId, RegistryEntry>,
    attachment: &LiveAgentAttachment,
) -> Option<&'a RegistryEntry> {
    use cma_operation_runner::fenced_timeout::start_agent_registry::{
        registry_attachment_matches, RegistryAttachmentTarget,
    };
    entries.get(&attachment.agent_id).filter(|entry| {
        registry_attachment_matches(
            RegistryAttachmentTarget {
                conversation: &attachment.conversation_id,
                generation: attachment.runtime_generation,
                fence: attachment.authority_fence,
            },
            RegistryAttachmentTarget {
                conversation: &entry.conversation_id,
                generation: entry.runtime_generation,
                fence: entry.authority_fence,
            },
            attachment.nonce,
            entry.nonce,
        )
    })
}

fn validate_replacement(
    existing: &RegistryEntry,
    conversation_id: &str,
    runtime_generation: u64,
    authority_fence: u64,
) -> Result<(), LiveAgentRegistryError> {
    if existing.runtime_generation > runtime_generation
        || (existing.runtime_generation == runtime_generation
            && existing.authority_fence > authority_fence)
    {
        return Err(LiveAgentRegistryError::StaleGeneration);
    }
    if existing.runtime_generation == runtime_generation
        && existing.conversation_id != conversation_id
    {
        return Err(LiveAgentRegistryError::ConversationMismatch);
    }
    Ok(())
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
        runtime_generation.is_none_or(|generation| entry.runtime_generation == generation)
            && entry.authority_fence <= authority_fence
    });
    if should_remove {
        if let Some(entry) = entries.remove(agent_id) {
            entry.task.abort();
        }
    }
}
