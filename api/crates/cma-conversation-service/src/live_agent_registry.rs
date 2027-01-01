//! Live Agent attachments, publication and retirement under the registry guard.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use crate::live_recovery::LiveAgentAttachmentIdentity;
use crate::live_registry_rules::{
    registry_fence_generation, registry_keep_lock, registry_open_writer, registry_owner_ready,
    registry_prune_locks,
    registry_published_current, registry_resolve_identity, registry_rollback_staged,
    registry_runtime_fence, registry_settings_read, registry_settings_wait, registry_target_available,
    RegistryLookup, RegistrySettingsRead,
};
use crate::ownership;
use layer2_core::agent_ownership::{Authority, OwnershipCoordinator, OwnershipToken};
use layer2_core::sandbox::{
    AgentRuntimeConnection, AgentRuntimeError, AgentRuntimeInputSender as ConversationInputSender,
    AgentRuntimeRegistry, AgentRuntimeTarget, AgentRuntimeUpdate as ConversationUpdate,
    AgentUpdateRecorder,
};
use layer2_core::{AgentId, RuntimeCapabilities};
use tokio::sync::{mpsc, oneshot};
use tokio::task::AbortHandle;

mod authority;
#[doc(hidden)]
pub mod fixture;
mod native;
mod publication;
mod recovery;

pub use crate::live_authority::LiveAgentRegistryError;
pub use authority::VerifiedRuntimeAttachment;
use authority::{fence_authority, validate_authority, AuthorityWatermark};
pub use native::{LiveAgentConnectionLossHandler, RegistryHost};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveAgentTarget {
    pub agent_id: AgentId,
    pub conversation_id: String,
    pub runtime_generation: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveAgentAttachment {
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
    // formal: core — Return the original sender only while its channel is open. | live_registry_rules::registry_open_writer
    fn sender(&self) -> Option<&ConversationInputSender> {
        registry_open_writer(self.input.is_closed(), &self.input)
    }
}

#[derive(Default)]
struct RegistryState {
    entries: HashMap<AgentId, RegistryEntry>,
    staged: HashMap<AgentId, RegistryEntry>,
    watermarks: HashMap<AgentId, AuthorityWatermark>,
}

#[derive(Default)]
pub struct LiveAgentRegistry<Host: RegistryHost> {
    host: Host,
    ownership: OnceLock<Arc<layer2_core::agent_ownership::OwnershipCoordinator>>,
    state: Mutex<RegistryState>,
    verified_attachment_locks: Mutex<HashMap<AgentId, Weak<tokio::sync::Mutex<()>>>>,
    next_nonce: AtomicU64,
    loss_handler: OnceLock<Arc<dyn LiveAgentConnectionLossHandler<Host>>>,
}

impl<Host: RegistryHost> LiveAgentRegistry<Host> {
    // formal: core — Read the Agent-keyed entry under the original lock and pass it to the owner observation. | ownership::recording_owner
    pub fn owned_target_is_recording(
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

    // formal: no decision — Install the supplied ownership coordinator once.
    pub fn install_ownership(&self, coordinator: Arc<OwnershipCoordinator>) {
        let _ = self.ownership.set(coordinator);
    }

    // formal: core — Project a refused owner read to stale generation as before. | ownership::attachment_owner_plan
    fn attachment_owner(
        &self,
        id: &AgentId,
    ) -> Result<Option<Arc<Authority>>, LiveAgentRegistryError> {
        ownership::attachment_owner(self.ownership.get().map(Arc::as_ref), id)
            .map_err(|_| LiveAgentRegistryError::StaleGeneration)
    }

    // formal: core — Abort the original tasks selected for the given owner in both maps. | ownership::exact_owner
    pub fn detach_owner(&self, token: &OwnershipToken) {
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
    // formal: core — Keep both Agent-keyed observations under the same registry guard. | capacity::active_watermark
    pub fn recovery_attachment_is_active(
        &self,
        target: &LiveAgentTarget,
        authority_fence: u64,
    ) -> bool {
        crate::capacity::recovery_attachment_is_active(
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
    // formal: core — Prune at the checked threshold and retain only live weak references before reusing or allocating the Agent lock. | live_registry_rules::registry_prune_locks
    pub async fn lock_verified_attachment(&self, id: &AgentId) -> tokio::sync::OwnedMutexGuard<()> {
        let lock = {
            let mut locks = self
                .verified_attachment_locks
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if registry_prune_locks(locks.len()) {
                locks.retain(|_, lock| registry_keep_lock(lock.strong_count()));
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

    // formal: core — Pass the original published map under the registry lock to the checked target observation. | live_registry_rules::registry_target_available
    pub fn target_is_attached(&self, target: &LiveAgentTarget) -> bool {
        target_matches_published(&self.lock().entries, target)
    }

    // formal: core — Read the original writer before observing the owner of a published entry. | live_registry_rules::registry_published_current
    pub fn has_published_entry(&self, agent_id: &AgentId) -> bool {
        self.lock().entries.get(agent_id).is_some_and(|entry| {
            registry_published_current(
                entry.published,
                || entry.input.sender().is_some(),
                || {
                    entry
                        .manager_authority
                        .as_ref()
                        .is_none_or(|owner| owner.is_current())
                },
            )
        })
    }

    // formal: core — Take the guard only for an insertion receipt and remove and abort only the same staged entry. | live_registry_rules::registry_rollback_staged
    pub fn rollback(&self, attachment: &LiveAgentAttachment) {
        if !attachment.inserted {
            return;
        }
        let mut state = self.lock();
        let retained = state
            .staged
            .get(&attachment.agent_id)
            .map(RegistryEntry::recovery_identity);
        if registry_rollback_staged(
            attachment.inserted,
            attachment.recovery_identity(),
            retained,
        ) {
            if let Some(entry) = state.staged.remove(&attachment.agent_id) {
                entry.task.abort();
            }
        }
    }

    // formal: core — Read the original watermark only if the request has no generation. Fence before consulting either entry map. | live_registry_rules::registry_fence_generation
    pub fn fence(&self, agent_id: &AgentId, runtime_generation: Option<u64>, authority_fence: u64) {
        let mut state = self.lock();
        let generation = registry_fence_generation(runtime_generation, || {
            state
                .watermarks
                .get(agent_id)
                .map(|watermark| watermark.runtime_generation)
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

    // formal: no decision — Recover the same registry guard if the native mutex is poisoned.
    fn lock(&self) -> std::sync::MutexGuard<'_, RegistryState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl<Host: RegistryHost> LiveAgentRegistry<Host> {
    // formal: core — Return the first error from generation, scoped owner, published identity, manager currency and open writer. | live_registry_rules::registry_owner_ready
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
        let expected_owner = owner.map(ownership::stamp);
        let retained_owner = entry
            .manager_authority
            .as_ref()
            .map(|bound| ownership::stamp(&bound.token));
        if !registry_owner_ready(
            target.runtime_generation,
            entry.runtime_generation,
            expected_owner,
            retained_owner,
            || entry.task.is_finished(),
        ) {
            return Err(AgentRuntimeError::StaleGeneration);
        }
        match registry_resolve_identity(
            &target.conversation_id,
            &entry.conversation_id,
            entry.published,
            || {
                entry
                    .manager_authority
                    .as_ref()
                    .is_none_or(|owner| owner.is_current())
            },
        ) {
            RegistryLookup::Ready => {}
            RegistryLookup::MissingConnection => return Err(AgentRuntimeError::NotFound),
            RegistryLookup::StaleManager => return Err(AgentRuntimeError::StaleGeneration),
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
impl<Host: RegistryHost> AgentRuntimeRegistry for LiveAgentRegistry<Host> {
    // formal: core — Ask for the original target with no explicit owner token. | live_registry_rules::registry_owner_ready
    async fn resolve(
        &self,
        target: &AgentRuntimeTarget,
    ) -> Result<AgentRuntimeConnection, AgentRuntimeError> {
        self.resolve_target(target, None)
    }

    // formal: core — Recover only a missing scoped connection, wait on the retained owner's deadline, then recheck the same scope. | live_registry_rules::registry_settings_read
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
        match registry_settings_read(self.resolve_target(target, Some(&owner.token))) {
            RegistrySettingsRead::Recover => {}
            RegistrySettingsRead::Return(result) => return result,
        }
        let handler = self.loss_handler.get().ok_or(AgentRuntimeError::NotFound)?;
        let until = owner
            .established_deadline()
            .ok_or(AgentRuntimeError::StaleGeneration)?;
        let wait = tokio::time::timeout_at(
            until,
            handler.await_missing_attachment(target, self, &owner.token),
        )
        .await;
        registry_settings_wait(wait)?;
        self.resolve_target(target, Some(&owner.token))
    }

    // formal: no decision — Request retirement of the original target with no writer constraint.
    async fn request_reconnect(
        &self,
        target: &AgentRuntimeTarget,
    ) -> Result<(), AgentRuntimeError> {
        self.reconnect_target(target, None).await
    }

    // formal: no decision — Carry the exact supplied writer to the existing reconnect flow.
    async fn reconnect_settings_writer(
        &self,
        target: &AgentRuntimeTarget,
        writer: &ConversationInputSender,
    ) -> Result<(), AgentRuntimeError> {
        self.reconnect_target(target, Some(writer)).await
    }

    // formal: no decision — Forward the unresolved target to recovery.
    async fn recover_missing_attachment(&self, target: &AgentRuntimeTarget) {
        self.recover_unresolved(target).await;
    }

    // formal: core — Refuse an absent authority fence before changing the registry. | live_registry_rules::registry_runtime_fence
    async fn fence(
        &self,
        agent_id: &AgentId,
        authority_fence: u64,
    ) -> Result<(), AgentRuntimeError> {
        if !registry_runtime_fence(authority_fence) {
            return Err(AgentRuntimeError::StaleGeneration);
        }
        LiveAgentRegistry::fence(self, agent_id, None, authority_fence);
        Ok(())
    }
}

impl RegistryEntry {
    // formal: no decision — Borrow the four original entry coordinates for recovery.
    fn recovery_identity(&self) -> crate::live_recovery_selection::AttachmentIdentity<'_> {
        crate::live_recovery_selection::AttachmentIdentity {
            conversation: &self.conversation_id,
            generation: self.runtime_generation,
            fence: self.authority_fence,
            nonce: self.nonce,
        }
    }
}

impl LiveAgentAttachment {
    // formal: no decision — Borrow the four original receipt coordinates for recovery.
    fn recovery_identity(&self) -> crate::live_recovery_selection::AttachmentIdentity<'_> {
        crate::live_recovery_selection::AttachmentIdentity {
            conversation: &self.conversation_id,
            generation: self.runtime_generation,
            fence: self.authority_fence,
            nonce: self.nonce,
        }
    }
}

// formal: core — Look up the exact Agent key and match the original conversation, generation, fence and nonce. | live_recovery_selection::live_recovery_attachment
fn exact_entry<'a>(
    entries: &'a HashMap<AgentId, RegistryEntry>,
    attachment: &LiveAgentAttachment,
) -> Option<&'a RegistryEntry> {
    use crate::live_recovery_selection::{live_recovery_attachment, AttachmentSlot};

    entries.get(&attachment.agent_id).filter(|entry| {
        live_recovery_attachment(
            attachment.recovery_identity(),
            entry.recovery_identity(),
            AttachmentSlot::Receipt,
        )
    })
}

// formal: no decision — Copy the exact registry entry coordinates and supplied insertion flag into the receipt.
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

// formal: core — Read the open sender before comparing target coordinates and before reading the retained owner. | live_registry_rules::registry_target_available
fn target_matches_published(
    entries: &HashMap<AgentId, RegistryEntry>,
    target: &LiveAgentTarget,
) -> bool {
    entries.get(&target.agent_id).is_some_and(|entry| {
        registry_target_available(
            (&target.conversation_id, target.runtime_generation),
            (&entry.conversation_id, entry.runtime_generation),
            entry.published,
            || entry.input.sender().is_some(),
            || {
                entry
                    .manager_authority
                    .as_ref()
                    .is_none_or(|owner| owner.is_current())
            },
        )
    })
}

// formal: core — Remove and abort only the checked Agent entry at or below the accepted fence. | live_recovery_selection::registry_remove_fenced
fn remove_fenced_entry(
    entries: &mut HashMap<AgentId, RegistryEntry>,
    agent_id: &AgentId,
    runtime_generation: Option<u64>,
    authority_fence: u64,
) {
    let should_remove = entries.get(agent_id).is_some_and(|entry| {
        crate::live_recovery_selection::registry_remove_fenced(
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
