use super::*;
use layer3_adapter::{
    agent_sandbox::AgentSandboxClient,
    hosted::{HostedControlTransport, HostedMutation, HostedMutationReceipt},
    wire::ResponseFrame,
    RuntimeStatus,
};

type Fault = (bool, String, &'static str, serde_json::Value);

pub(super) struct StatusTransport {
    client: AgentSandboxClient,
    state: Arc<Mutex<api::ApiState>>,
    pub entered: tokio::sync::Notify,
    stall: AtomicBool,
    replacement_boot: AtomicBool,
    pub fired: AtomicBool,
    pub responses: AtomicUsize,
    pub fault: Mutex<Option<Fault>>,
}
impl StatusTransport {
    pub fn new(client: AgentSandboxClient, state: Arc<Mutex<api::ApiState>>) -> Self {
        Self {
            client,
            state,
            entered: Default::default(),
            stall: AtomicBool::new(true),
            replacement_boot: AtomicBool::new(false),
            fired: AtomicBool::new(false),
            responses: AtomicUsize::new(0),
            fault: Mutex::new(None),
        }
    }
    pub(super) fn replaced_boot(&self) {
        self.replacement_boot.store(true, Ordering::SeqCst);
        self.stall.store(false, Ordering::SeqCst);
    }
    fn boundary(&self, after: bool) {
        let fault = self.fault.lock().unwrap();
        if let Some((point, path, pointer, value)) = fault.as_ref() {
            if *point == after && !self.fired.swap(true, Ordering::SeqCst) && !value.is_null() {
                *self
                    .state
                    .lock()
                    .unwrap()
                    .rows
                    .get_mut(path)
                    .unwrap()
                    .pointer_mut(pointer)
                    .unwrap() = value.clone();
            }
        }
    }
}

#[async_trait::async_trait]
impl HostedControlTransport for StatusTransport {
    async fn bind_runtime(&self, _: &RuntimeHandle, _: &str) -> layer3_adapter::Result<()> {
        Ok(())
    }
    async fn exchange(
        &self,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> layer3_adapter::Result<ResponseFrame> {
        let RequestFrame::RuntimeStatus(request) = request else {
            panic!("only status is authorized")
        };
        if self.stall.swap(false, Ordering::SeqCst) {
            self.entered.notify_one();
            std::future::pending::<()>().await;
        }
        self.boundary(false);
        self.client.pod_binding(handle).await?;
        // Capture a reply from the original dispatched request. A subsequent
        // mutation must be refused by the production backend/adapter checks.
        let response = ResponseFrame::RuntimeStatus(RuntimeStatus {
            sandbox_id: request.sandbox_id,
            generation: request.generation,
            home_identity: request.home_identity,
            boot_id: if self.replacement_boot.load(Ordering::SeqCst) {
                "b"
            } else {
                "a"
            }
            .repeat(32),
            installation_ready: true,
            credential_ready: true,
            restore_pending: false,
            agent_processes: 1,
            agent_filesystem: false,
            agent_attachment_upload: false,
            agent_skill_install: true,
            agent_skill_upgrade: false,
            agent_model_catalog: true,
            agent_browser: false,
            exact_github_credential_route: false,
            github_repository_scope: false,
        });
        self.responses.fetch_add(1, Ordering::SeqCst);
        self.boundary(true);
        Ok(response)
    }
    async fn exchange_mutation(
        &self,
        _: &RuntimeHandle,
        _: &HostedMutation,
    ) -> layer3_adapter::Result<HostedMutationReceipt> {
        panic!("reconciliation must not issue runtime mutations")
    }
    async fn retire(&self, _: &RuntimeHandle) -> layer3_adapter::Result<()> {
        assert!(self.replacement_boot.load(Ordering::SeqCst));
        Ok(())
    }
}
