//! Application recorder and durable recovery for the Conversation Service registry.

use cma_conversation_service::live_agent_registry::{RegistryHost, VerifiedRuntimeAttachment};
use layer2_core::agent_ownership::OwnershipToken;
use layer2_core::sandbox::{AgentRuntimeTarget, AgentUpdateRecorder};
use layer2_core::AgentId;
#[cfg(test)]
use layer2_core::RuntimeCapabilities;
use layer3_adapter::{ConversationInputSender, ConversationUpdate};
use std::sync::{Arc, OnceLock, Weak};
use tokio::sync::{mpsc, oneshot};
use tokio::task::AbortHandle;

use crate::store::agent_runtime_attachment::RuntimeAttachmentWitness;

#[path = "live_agents/budget_port.rs"]
mod budget;
#[cfg(test)]
#[path = "live_agents/capacity_tests.rs"]
mod capacity_tests;
#[path = "live_agents/recovery_port.rs"]
mod recovery;
#[cfg(test)]
#[path = "live_agents/recovery_output_tests.rs"]
mod recovery_output_tests;
#[path = "live_agents/updates_port.rs"]
mod updates;

pub(crate) use cma_conversation_service::live_agent_registry::{
    LiveAgentAttachment, LiveAgentConnectionLossHandler, LiveAgentRegistryError, LiveAgentTarget,
};
pub(crate) use cma_conversation_service::live_recovery::{
    LiveAgentAttachmentIdentity, OnDemandAttachments,
};
pub(crate) use recovery::DurableAgentConnectionLossHandler;
pub(super) use updates::RetainedOutput;
#[cfg(test)]
pub(crate) use updates::{record_update as record_update_for_test, spawn_update_task};

pub(crate) type LiveAgentRegistry =
    cma_conversation_service::live_agent_registry::LiveAgentRegistry<CmaRegistryHost>;

#[derive(Default)]
pub(crate) struct CmaRegistryHost {
    #[cfg(test)]
    pub(crate) before_missing_attachment:
        std::sync::Mutex<Option<(oneshot::Sender<()>, oneshot::Receiver<()>)>>,
}

impl RegistryHost for CmaRegistryHost {
    fn spawn_recorder(
        registry: Weak<LiveAgentRegistry>,
        activated: oneshot::Receiver<LiveAgentAttachmentIdentity>,
        updates: mpsc::Receiver<ConversationUpdate>,
        recorder: Arc<dyn AgentUpdateRecorder>,
    ) -> AbortHandle {
        updates::spawn_update_task(registry, activated, updates, recorder)
    }

    async fn before_missing_attachment(&self) {
        #[cfg(test)]
        {
            let pause = self.before_missing_attachment.lock().unwrap().take();
            if let Some((observed, resume)) = pause {
                let _ = observed.send(());
                let _ = resume.await;
            }
        }
    }
}

#[cfg(test)]
impl cma_conversation_service::live_agent_registry::fixture::RegistryFixtureHost
    for CmaRegistryHost
{
    fn spawn_observed(
        registry: Weak<LiveAgentRegistry>,
        activated: oneshot::Receiver<LiveAgentAttachmentIdentity>,
        updates: mpsc::Receiver<ConversationUpdate>,
        recorder: Arc<dyn AgentUpdateRecorder>,
    ) -> (AbortHandle, oneshot::Receiver<()>) {
        updates::spawn_observed(registry, activated, updates, recorder)
    }
}

pub(crate) trait AttachVerifiedRuntime {
    fn attach_verified_runtime(
        &self,
        witness: &RuntimeAttachmentWitness,
        input: ConversationInputSender,
        updates: mpsc::Receiver<ConversationUpdate>,
        recorder: Arc<dyn AgentUpdateRecorder>,
    ) -> Result<LiveAgentAttachment, LiveAgentRegistryError>;
}

impl AttachVerifiedRuntime for Arc<LiveAgentRegistry> {
    fn attach_verified_runtime(
        &self,
        witness: &RuntimeAttachmentWitness,
        input: ConversationInputSender,
        updates: mpsc::Receiver<ConversationUpdate>,
        recorder: Arc<dyn AgentUpdateRecorder>,
    ) -> Result<LiveAgentAttachment, LiveAgentRegistryError> {
        self.attach_verified(
            VerifiedRuntimeAttachment {
                agent: &witness.agent.id,
                sandbox: &witness.sandbox.id,
                conversation: &witness.attachment.conversation_id,
                generation: witness.attachment.conversation_generation,
                fence: witness.attachment.authority_fence,
                capabilities: &witness.agent.capabilities,
            },
            input,
            updates,
            recorder,
        )
    }
}
