use layer3_adapter::{wire::v4, *};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tokio::sync::mpsc;

#[derive(Default)]
pub(super) struct Probe {
    pub calls: AtomicUsize,
    pub active: AtomicUsize,
    pub peak: AtomicUsize,
    pub enabled: AtomicBool,
    pub delay_ms: AtomicUsize,
    pub control_delay_ms: AtomicUsize,
}
struct Active<'a>(&'a Probe);
impl Drop for Active<'_> {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::SeqCst);
    }
}
#[async_trait::async_trait]
impl BrowserAdapter for Probe {
    async fn browser_control(
        &self,
        _: &RuntimeHandle,
        _: &BrowserControlRequest,
    ) -> Result<BrowserControlReceipt> {
        tokio::time::sleep(std::time::Duration::from_millis(
            self.control_delay_ms.load(Ordering::SeqCst) as u64,
        ))
        .await;
        Err(AdapterError::Unsupported(
            "no browser control in fixture".into(),
        ))
    }

    async fn browser(
        &self,
        _: &RuntimeHandle,
        request: &BrowserRequest,
    ) -> layer3_adapter::Result<BrowserReceipt> {
        assert!(matches!(request.operation, BrowserOperation::Status));
        self.calls.fetch_add(1, Ordering::SeqCst);
        let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak.fetch_max(active, Ordering::SeqCst);
        let _active = Active(self);
        tokio::time::sleep(std::time::Duration::from_millis(
            self.delay_ms.load(Ordering::SeqCst) as u64,
        ))
        .await;
        Ok(BrowserReceipt {
            agent_id: request.agent_id.clone(),
            boot_id: request.boot_id.clone(),
            observation: BrowserObservation::idle(if self.enabled.load(Ordering::SeqCst) {
                BrowserState::Ready
            } else {
                BrowserState::NotEnabled
            }),
        })
    }
}
#[async_trait::async_trait]
impl SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes> for Probe {
    fn browser(&self) -> Option<&dyn BrowserAdapter> {
        Some(self)
    }
    fn capabilities(&self) -> AdapterCapabilities {
        panic!("unexpected runtime effect")
    }
    async fn provision(&self, _spec: &SandboxSpec) -> Result<RuntimeHandle> {
        panic!("unexpected runtime effect")
    }

    async fn bootstrap_runtime(
        &self,
        _handle: &RuntimeHandle,
        _request: &v4::BootstrapRuntimeRequest,
    ) -> Result<v4::BootstrapRuntimeResponse> {
        panic!("unexpected runtime effect")
    }

    async fn initialize_workspace(
        &self,
        _handle: &RuntimeHandle,
        _request: &v4::InitializeWorkspaceRequest,
    ) -> Result<v4::InitializeWorkspaceResponse> {
        panic!("unexpected runtime effect")
    }

    async fn remove_workspace(
        &self,
        _handle: &RuntimeHandle,
        _request: &v4::RemoveWorkspaceRequest,
    ) -> Result<v4::RemoveWorkspaceResponse> {
        panic!("unexpected runtime effect")
    }

    async fn prepare_agent_resources(
        &self,
        _handle: &RuntimeHandle,
        _request: &v4::PrepareAgentResourcesRequest,
    ) -> Result<v4::PrepareAgentResourcesResponse> {
        panic!("unexpected runtime effect")
    }

    async fn open_agent_complete(
        &self,
        _handle: &RuntimeHandle,
        _request: &v4::OpenAgentCompleteRequest,
    ) -> Result<v4::OpenAgentCompleteResponse> {
        panic!("unexpected runtime effect")
    }

    async fn purge_agent_slot(
        &self,
        _handle: &RuntimeHandle,
        _request: &v4::PurgeAgentSlotRequest,
    ) -> Result<v4::PurgeAgentSlotResponse> {
        panic!("unexpected runtime effect")
    }

    async fn stop_agent(
        &self,
        _handle: &RuntimeHandle,
        _request: &v4::StopAgentRequest,
    ) -> Result<v4::StopAgentResponse> {
        panic!("unexpected runtime effect")
    }

    async fn restore_and_reopen_batch(
        &self,
        _handle: &RuntimeHandle,
        _request: &v4::RestoreAndReopenBatchRequest,
    ) -> Result<v4::RestoreAndReopenBatchResponse> {
        panic!("unexpected runtime effect")
    }

    async fn reconnect_agent(
        &self,
        _handle: &RuntimeHandle,
        _authority_fence: u64,
        _request: &AgentOpenRequest,
        _retained_settings: layer3_adapter::RetainedAgentSettings,
        _conversation_id: &str,
        _updates: mpsc::Sender<ConversationUpdate>,
    ) -> Result<ConversationChannel> {
        panic!("unexpected runtime effect")
    }
    async fn resources(&self, _handle: &RuntimeHandle) -> Result<ResourceReading> {
        panic!("unexpected runtime effect")
    }
    async fn teardown(&self, _handle: &RuntimeHandle) -> Result<()> {
        panic!("unexpected runtime effect")
    }
}
