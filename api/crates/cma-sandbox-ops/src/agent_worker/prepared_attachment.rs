//! Reuse or install a prepared Agent receiver under its original verified attachment lock.

use std::future::Future;

use cma_operation_runner::receiver::startup_reconnect_conversation_matches;
use layer2_core::{
    sandbox::{store::SandboxStoreError, Agent, Worktree},
    AgentId, SandboxId,
};
use layer3_adapter::{
    ConversationChannel, ConversationInputSender, ConversationUpdate, RetainedChoiceRestore,
};
use tokio::sync::mpsc;

use super::{
    connection_recovery_progress::same_recovery_observation,
    prepared_admission_rules::{prepared_attachment_deferred, prepared_owner_agent_matches},
    prepared_connection::prepared_worktree_fields_of,
    prepared_connection_rules::{
        prepared_connection_fenced, prepared_connection_identity_matches,
        PreparedConnectionIdentity,
    },
    prepared_readback_rules::{prepared_readback_unchanged, PreparedAttachmentFrame},
};

pub trait PreparedAttachmentPort: Sync {
    type AttachmentLock: Send;
    type Observation: Send + Sync;

    fn owner_agent(&self) -> &AgentId;
    fn owner_is_current(&self) -> bool;
    fn lock_attachment(&self) -> impl Future<Output = Self::AttachmentLock> + Send;
    fn read_attachment(
        &self,
    ) -> impl Future<Output = Result<Option<Self::Observation>, SandboxStoreError>> + Send;
    fn agent<'a>(&self, observation: &'a Self::Observation) -> &'a Agent;
    fn sandbox<'a>(&self, observation: &'a Self::Observation) -> &'a SandboxId;
    fn worktree<'a>(&self, observation: &'a Self::Observation) -> &'a Worktree;
    fn attachment<'a>(&self, observation: &'a Self::Observation) -> PreparedAttachmentFrame<'a>;
    fn records_attachment(&self, fence: u64) -> bool;
    fn published_fence(&self) -> Option<u64>;
    fn reconnect_prepared_receiver(
        &self,
        observation: &Self::Observation,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> impl Future<Output = Result<ConversationChannel, SandboxStoreError>> + Send;
    fn install(
        &self,
        observation: &Self::Observation,
        input: ConversationInputSender,
        updates: mpsc::Receiver<ConversationUpdate>,
    ) -> Result<(), SandboxStoreError>;
    fn record_restored_choices(
        &self,
        observation: &Self::Observation,
        restored: RetainedChoiceRestore,
    ) -> impl Future<Output = ()> + Send;
}

/// Return true when this attempt installed the exact prepared receiver.
/// A still-pending absolute operation or an existing recording returns false.
// formal: blocked — Keep the attachment lock through admission, reconnect, full readback, installation and final custody confirmation. Return the first refusal before later observations. | registry lock, ownership clock, Store and provider futures | prepared_owner_agent_matches, prepared_attachment_deferred, prepared_connection_identity_matches, prepared_connection_fenced, prepared_readback_unchanged | prepared_connection::prepared_attachment_records_the_original_effect_order
pub async fn attach_prepared_target(
    port: &impl PreparedAttachmentPort,
    agent_id: &AgentId,
    target: PreparedConnectionIdentity<'_>,
    update_buffer: usize,
) -> Result<bool, SandboxStoreError> {
    if !prepared_owner_agent_matches(port.owner_agent().as_str(), agent_id.as_str()) {
        return Err(SandboxStoreError::Conflict);
    }
    if !port.owner_is_current() {
        return Err(SandboxStoreError::Conflict);
    }
    let _attachment = port.lock_attachment().await;
    let observed = port
        .read_attachment()
        .await?
        .ok_or(SandboxStoreError::Conflict)?;
    let agent = port.agent(&observed);
    let managed = agent.managed_context_for_replay().is_some();
    let settings = !managed && agent.settings_pending();
    if prepared_attachment_deferred(managed, settings) {
        return Ok(false);
    }
    let original = port.attachment(&observed);
    if !prepared_connection_identity_matches(
        PreparedConnectionIdentity {
            sandbox: port.sandbox(&observed).as_str(),
            conversation: original.conversation,
            generation: original.conversation_generation,
        },
        target,
    ) {
        return Err(SandboxStoreError::Conflict);
    }
    if !port.owner_is_current() {
        return Err(SandboxStoreError::Conflict);
    }
    let fence = original.fence;
    let reuse = port.records_attachment(fence);
    if !reuse {
        if prepared_connection_fenced(port.published_fence(), fence) {
            return Err(SandboxStoreError::Conflict);
        }
        let (updates, receive) = mpsc::channel(update_buffer);
        let channel = port.reconnect_prepared_receiver(&observed, updates).await?;
        if !startup_reconnect_conversation_matches(
            target.conversation,
            channel.conversation_id.as_deref(),
        ) {
            return Err(SandboxStoreError::Conflict);
        }
        let current = port
            .read_attachment()
            .await?
            .ok_or(SandboxStoreError::Conflict)?;
        if !port.owner_is_current() {
            return Err(SandboxStoreError::Conflict);
        }
        if !prepared_readback_unchanged(
            (&original, &port.attachment(&current)),
            (
                &prepared_worktree_fields_of(port.worktree(&observed)),
                &prepared_worktree_fields_of(port.worktree(&current)),
            ),
        ) {
            return Err(SandboxStoreError::Conflict);
        }
        if !same_recovery_observation(agent, port.agent(&current)) {
            return Err(SandboxStoreError::Conflict);
        }
        if prepared_connection_fenced(port.published_fence(), fence) {
            return Err(SandboxStoreError::Conflict);
        }
        let restored = channel.input.restored_choices();
        port.install(&current, channel.input, receive)?;
        port.record_restored_choices(&current, restored).await;
    }
    if !port.owner_is_current() {
        return Err(SandboxStoreError::Conflict);
    }
    if !port.records_attachment(fence) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(!reuse)
}
