use layer3_adapter::{
    AdapterCapabilities, AgentOpenRequest, ConversationChannel, ConversationUpdate,
    ResourceReading, Result, RuntimeHandle, RuntimeStatus, SandboxAdapter, SandboxSpec,
};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Mutex,
};
use tokio::sync::mpsc;
pub(crate) struct Probe {
    pub calls: AtomicUsize,
    pub delay_ms: AtomicUsize,
    pub status: Mutex<Result<RuntimeStatus>>,
}
impl Probe {
    pub fn new(status: RuntimeStatus) -> Self {
        Self {
            calls: AtomicUsize::new(0),
            delay_ms: AtomicUsize::new(0),
            status: Mutex::new(Ok(status)),
        }
    }
}
#[async_trait::async_trait]
impl SandboxAdapter for Probe {
    async fn runtime_status(&self, _: &RuntimeHandle) -> Result<RuntimeStatus> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        tokio::time::sleep(std::time::Duration::from_millis(
            self.delay_ms.load(Ordering::SeqCst) as u64,
        ))
        .await;
        self.status.lock().unwrap().clone()
    }
    fn capabilities(&self) -> AdapterCapabilities {
        panic!("unexpected runtime effect")
    }
    async fn provision(&self, _spec: &SandboxSpec) -> Result<RuntimeHandle> {
        panic!("unexpected runtime effect")
    }
    async fn reconnect_agent(
        &self,
        _handle: &RuntimeHandle,
        _authority_fence: u64,
        _request: &AgentOpenRequest,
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
