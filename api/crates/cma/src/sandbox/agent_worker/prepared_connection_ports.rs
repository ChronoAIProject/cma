//! Bind the prepared attachment driver to private Store and live registry effects.

use cma_sandbox_ops::agent_worker::{
    prepared_attachment::{attach_prepared_target, PreparedAttachmentPort},
    prepared_connection::PreparedConnectionTarget,
    prepared_connection_rules::PreparedConnectionIdentity,
    prepared_readback_rules::PreparedAttachmentFrame,
    prepared_ready::PreparedReadyPort,
};
use layer2_core::{
    agent_ownership::Authority,
    sandbox::{store::SandboxStoreError, Agent, Worktree},
    AgentId, SandboxId,
};
use layer3_adapter::{
    ConversationChannel, ConversationInputSender, ConversationUpdate, RetainedChoiceRestore,
};
use tokio::sync::{mpsc, OwnedMutexGuard};

use super::startup_support::{records_attachment, UPDATE_BUFFER};
use super::AgentWorker;
use crate::{
    sandbox::live_agents::LiveAgentTarget,
    store::{agent_runtime_attachment::RuntimeAttachmentWitness, MongoSandboxStore},
};

pub(super) struct PreparedPorts<'a> {
    pub worker: &'a AgentWorker,
    pub store: &'a MongoSandboxStore,
    pub authority: &'a Authority,
    pub target: &'a LiveAgentTarget,
}

impl PreparedAttachmentPort for PreparedPorts<'_> {
    type AttachmentLock = OwnedMutexGuard<()>;
    type Observation = RuntimeAttachmentWitness;

    // formal: no decision — Borrow the original owner Agent ID.
    fn owner_agent(&self) -> &AgentId {
        &self.authority.token.agent_id
    }

    // formal: blocked — Observe live ownership on its clock. | Authority | prepared_connection::prepared_attachment_records_the_original_effect_order
    fn owner_is_current(&self) -> bool {
        self.authority.is_current()
    }

    // formal: blocked — Retain the private registry mutex guard for the driver. | registry mutex | prepared_connection::prepared_attachment_records_the_original_effect_order
    async fn lock_attachment(&self) -> Self::AttachmentLock {
        self.worker
            .dependencies
            .registry
            .lock_verified_attachment(&self.target.agent_id)
            .await
    }

    // formal: blocked — Read the same retained attachment through the original fenced Store snapshot. | MongoDB | prepared_connection::prepared_attachment_records_the_original_effect_order
    async fn read_attachment(&self) -> Result<Option<Self::Observation>, SandboxStoreError> {
        self.store
            .read_runtime_attachment(&self.authority.token, None)
            .await
    }

    // formal: no decision — Borrow the Agent from the actual Store witness.
    fn agent<'a>(&self, observation: &'a Self::Observation) -> &'a Agent {
        &observation.agent
    }

    // formal: no decision — Borrow the Sandbox ID from the actual Store witness.
    fn sandbox<'a>(&self, observation: &'a Self::Observation) -> &'a SandboxId {
        &observation.sandbox.id
    }

    // formal: no decision — Borrow the Worktree from the actual Store witness.
    fn worktree<'a>(&self, observation: &'a Self::Observation) -> &'a Worktree {
        &observation.worktree
    }

    // formal: blocked — Project the actual persisted attachment including its UUID bits. | UUID | prepared_connection::prepared_readback_keeps_attachment_and_worktree_fields
    fn attachment<'a>(&self, observation: &'a Self::Observation) -> PreparedAttachmentFrame<'a> {
        observation.attachment.prepared_readback_frame()
    }

    // formal: blocked — Observe the same private registry recording under the original token. | live registry | prepared_connection::prepared_attachment_records_the_original_effect_order
    fn records_attachment(&self, fence: u64) -> bool {
        records_attachment(
            &self.worker.dependencies.registry,
            self.target,
            &self.authority.token,
            fence,
        )
    }

    // formal: blocked — Borrow the published fence exactly as recorded in the registry. | live registry | prepared_connection::prepared_attachment_records_the_original_effect_order
    fn published_fence(&self) -> Option<u64> {
        self.worker
            .dependencies
            .registry
            .published_attachment(self.target)
            .map(|recording| recording.identity().authority_fence)
    }

    // formal: blocked — Reconnect the actual observed receiver without retained replay. | provider future | prepared_connection::prepared_attachment_records_the_original_effect_order
    async fn reconnect_prepared_receiver(
        &self,
        observation: &Self::Observation,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> Result<ConversationChannel, SandboxStoreError> {
        self.worker
            .reconnect_runtime_witness(self.authority, observation, updates, None)
            .await
            .map_err(SandboxStoreError::from)
    }

    // formal: blocked — Install the actual readback and forward the original receiver channel and recorder. | live registry | prepared_connection::prepared_attachment_records_the_original_effect_order
    fn install(
        &self,
        observation: &Self::Observation,
        input: ConversationInputSender,
        updates: mpsc::Receiver<ConversationUpdate>,
    ) -> Result<(), SandboxStoreError> {
        self.worker
            .dependencies
            .registry
            .attach_verified_runtime(
                observation,
                input,
                updates,
                self.worker.dependencies.updates.clone(),
            )
            .map(|_| ())
            .map_err(|_| SandboxStoreError::Conflict)
    }

    // formal: blocked — Write the original choice observation through the same Store boundary. | MongoDB | prepared_connection::prepared_attachment_records_the_original_effect_order
    async fn record_restored_choices(
        &self,
        observation: &Self::Observation,
        restored: RetainedChoiceRestore,
    ) {
        self.store
            .record_advisory_choice_restore(observation, restored)
            .await;
    }
}

pub(super) struct PreparedReadyEffects<'a> {
    pub worker: &'a AgentWorker,
    pub store: &'a MongoSandboxStore,
}

impl PreparedReadyPort for PreparedReadyEffects<'_> {
    // formal: blocked — Bind the original acquired authority and prepared identity to private attachment effects. | MongoDB and live registry | prepared_connection::prepared_attachment_records_the_original_effect_order
    async fn attach(
        &self,
        authority: &Authority,
        target: &PreparedConnectionTarget,
        sandbox: &SandboxId,
    ) -> Result<bool, SandboxStoreError> {
        let target = LiveAgentTarget {
            agent_id: target.agent_id.clone(),
            conversation_id: target.conversation_id.clone(),
            runtime_generation: target.runtime_generation,
        };
        let port = PreparedPorts {
            worker: self.worker,
            store: self.store,
            authority,
            target: &target,
        };
        let expected = PreparedConnectionIdentity {
            sandbox: sandbox.as_str(),
            conversation: &target.conversation_id,
            generation: target.runtime_generation,
        };
        attach_prepared_target(&port, &target.agent_id, expected, UPDATE_BUFFER).await
    }

    // formal: blocked — Wake the original Agent through the command scheduler. | scheduler wake | prepared_connection::prepared_ready_wakes_after_confirmed_ownership
    fn wake_agent(&self, agent: &AgentId) {
        self.worker.wake_command_scheduler(agent);
    }

    // formal: blocked — Publish the original Sandbox notification through the Store. | MongoDB notifier | prepared_connection::prepared_ready_wakes_after_confirmed_ownership
    fn notify_sandbox(&self, sandbox: &SandboxId) {
        self.store.notify_prepared_agent_command_ready(sandbox);
    }
}
