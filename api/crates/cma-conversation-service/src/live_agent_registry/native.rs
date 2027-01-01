//! Native recorder and recovery effects required by the live Agent registry.

use super::LiveAgentRegistry;
use crate::live_recovery::LiveAgentAttachmentIdentity;
use layer2_core::agent_ownership::OwnershipToken;
use layer2_core::sandbox::{AgentRuntimeTarget, AgentRuntimeUpdate, AgentUpdateRecorder};
use std::future::Future;
use std::sync::{Arc, Weak};
use tokio::sync::{mpsc, oneshot};
use tokio::task::AbortHandle;

pub trait RegistryHost: Default + Send + Sync + Sized + 'static {
    fn spawn_recorder(
        registry: Weak<LiveAgentRegistry<Self>>,
        activated: oneshot::Receiver<LiveAgentAttachmentIdentity>,
        updates: mpsc::Receiver<AgentRuntimeUpdate>,
        recorder: Arc<dyn AgentUpdateRecorder>,
    ) -> AbortHandle;

    fn before_missing_attachment(&self) -> impl Future<Output = ()> + Send;
}

#[async_trait::async_trait]
pub trait LiveAgentConnectionLossHandler<Host: RegistryHost>: Send + Sync {
    async fn connection_lost(&self, attachment: LiveAgentAttachmentIdentity);

    // formal: no decision — The default handler has no missing-attachment effect.
    async fn missing_attachment(
        &self,
        _target: &AgentRuntimeTarget,
        _registry: &LiveAgentRegistry<Host>,
    ) {
    }

    // formal: no decision — The default handler returns immediately for a settings wait.
    async fn await_missing_attachment(
        &self,
        _target: &AgentRuntimeTarget,
        _registry: &LiveAgentRegistry<Host>,
        _owner: &OwnershipToken,
    ) {
    }

    // formal: no decision — Forward the original attachment to the installed loss handler.
    async fn publication_lost(&self, attachment: LiveAgentAttachmentIdentity, _next_fence: u64) {
        self.connection_lost(attachment).await;
    }
}
