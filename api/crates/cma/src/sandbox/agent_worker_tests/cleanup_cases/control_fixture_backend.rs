use super::*;
use layer3_adapter::hosted::{
    HostedAgentOpenSettings, HostedBackend, HostedMutation, HostedMutationReceipt,
};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::v4::{
    OpenAgentCompleteRequest, OpenAgentCompleteResponse, RestartAgentRequest, RestartAgentResponse,
};
use layer3_adapter::wire::{RequestFrame, ResponseFrame};
use tokio::sync::oneshot;

pub(super) struct HeldRestartReply {
    pub(super) observed: oneshot::Sender<RestartAgentResponse>,
    pub(super) release: oneshot::Receiver<()>,
    pub(super) delivered: oneshot::Sender<bool>,
}

pub(super) struct ControlFixtureBackend {
    pub(super) inner: InMemoryHostedBackend,
    pub(super) hold: Mutex<Option<HeldRestartReply>>,
    pub(super) inspection: Arc<Mutex<Option<HeldInspection>>>,
    pub(super) refuse_open: bool,
}

pub(super) struct HeldInspection {
    pub(super) observed: oneshot::Sender<()>,
    pub(super) release: oneshot::Receiver<()>,
}

#[async_trait::async_trait]
impl HostedBackend for ControlFixtureBackend {
    async fn provision(
        &self,
        request: ProviderSandboxRequest,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        self.inner.provision(request).await
    }

    async fn adopt(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
    ) -> layer3_adapter::Result<Option<layer3_adapter::RuntimeObservation>> {
        let inspection = self.inspection.lock().unwrap().take();
        if let Some(inspection) = inspection {
            inspection.observed.send(()).unwrap();
            inspection.release.await.unwrap();
        }
        self.inner.adopt(handle, request).await
    }

    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> layer3_adapter::Result<ResponseFrame> {
        self.inner.exchange(handle, request).await
    }

    async fn exchange_mutation(
        &self,
        handle: &RuntimeHandle,
        request: &HostedMutation,
    ) -> layer3_adapter::Result<HostedMutationReceipt> {
        self.inner.exchange_mutation(handle, request).await
    }

    async fn restart_agent(
        &self,
        handle: &RuntimeHandle,
        request: &RestartAgentRequest,
    ) -> layer3_adapter::Result<RestartAgentResponse> {
        let reply = self.inner.restart_agent(handle, request).await?;
        let hold = self.hold.lock().unwrap().take();
        let Some(hold) = hold else { return Ok(reply) };
        let (send, receive) = oneshot::channel();
        hold.observed.send(reply.clone()).unwrap();
        // The receiver can retain an acknowledgement after the caller times out.
        tokio::spawn(async move {
            if hold.release.await.is_ok() {
                let _ = hold.delivered.send(send.send(reply).is_ok());
            }
        });
        receive
            .await
            .map_err(|_| AdapterError::Unavailable("fixture reply abandoned".into()))
    }

    async fn open_agent_complete(
        &self,
        handle: &RuntimeHandle,
        request: &OpenAgentCompleteRequest,
    ) -> layer3_adapter::Result<OpenAgentCompleteResponse> {
        if self.refuse_open {
            return Err(AdapterError::Rejected("fixture refused startup".into()));
        }
        self.inner.open_agent_complete(handle, request).await
    }

    async fn attach_agent(
        &self,
        handle: &RuntimeHandle,
        slot: &AgentSlot,
        authority_fence: u64,
        conversation_id: &str,
        cwd: &str,
        settings: HostedAgentOpenSettings,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<layer3_adapter::ConversationChannel> {
        self.inner
            .attach_agent(
                handle,
                slot,
                authority_fence,
                conversation_id,
                cwd,
                settings,
                updates,
            )
            .await
    }

    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.inner.teardown(handle).await
    }
}
