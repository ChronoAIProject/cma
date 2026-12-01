use super::*;
use crate::sandbox::worker_tests::native_suspension_tests::status_reuse_tests::ReviveRuntime;
use layer3_adapter::wire::v4::{RestoreAndReopenBatchRequest, RestoreAndReopenBatchResponse};
use layer3_adapter::{
    AdapterError, RuntimeAdoptionRequest, RuntimeProvisionRequest, RuntimeStatus,
    RuntimeTransitionAction, RuntimeTransitionPermit,
};

pub(super) struct DeadlineReceiver {
    runtime: ReviveRuntime,
    pub(super) calls: Mutex<Vec<Vec<(String, String)>>>,
    lose_reply: bool,
    source_generation: u64,
    successor_generation: u64,
    pub(super) fenced: AtomicBool,
    suspended: AtomicBool,
    pub(super) checked_absence: AtomicBool,
}

impl DeadlineReceiver {
    pub(super) fn new(
        parent: &Sandbox,
        source_generation: u64,
        successor_generation: u64,
        lose_reply: bool,
    ) -> Self {
        Self {
            runtime: ReviveRuntime::new(parent, successor_generation),
            calls: Mutex::new(Vec::new()),
            lose_reply,
            source_generation,
            successor_generation,
            fenced: AtomicBool::new(false),
            suspended: AtomicBool::new(false),
            checked_absence: AtomicBool::new(false),
        }
    }
}

#[async_trait::async_trait]
impl SandboxAdapter for DeadlineReceiver {
    fn capabilities(&self) -> layer3_adapter::AdapterCapabilities {
        self.runtime.capabilities()
    }

    async fn provision(
        &self,
        spec: &layer3_adapter::SandboxSpec,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        self.runtime.provision(spec).await
    }

    async fn reconnect_agent(
        &self,
        handle: &RuntimeHandle,
        generation: u64,
        request: &layer3_adapter::AgentOpenRequest,
        conversation: &str,
        updates: tokio::sync::mpsc::Sender<layer3_adapter::ConversationUpdate>,
    ) -> layer3_adapter::Result<layer3_adapter::ConversationChannel> {
        self.runtime
            .reconnect_agent(handle, generation, request, conversation, updates)
            .await
    }

    async fn resources(
        &self,
        handle: &RuntimeHandle,
    ) -> layer3_adapter::Result<layer3_adapter::ResourceReading> {
        self.runtime.resources(handle).await
    }

    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.runtime.teardown(handle).await
    }

    async fn prepare_runtime_transition(
        &self,
        request: &RuntimeAdoptionRequest,
        operation: &str,
        action: RuntimeTransitionAction,
    ) -> layer3_adapter::Result<RuntimeTransitionPermit> {
        if action == RuntimeTransitionAction::Suspend {
            assert!(self.fenced.load(Ordering::SeqCst));
            assert_eq!(request.generation, self.successor_generation);
            let mut permit = self
                .runtime
                .prepare_runtime_transition(request, operation, RuntimeTransitionAction::Resume)
                .await?;
            permit.action = action;
            return Ok(permit);
        }
        self.runtime
            .prepare_runtime_transition(request, operation, action)
            .await
    }

    async fn resume_runtime_with_permit(
        &self,
        previous: &RuntimeAdoptionRequest,
        successor: &RuntimeProvisionRequest,
        permit: &RuntimeTransitionPermit,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        self.runtime
            .resume_runtime_with_permit(previous, successor, permit)
            .await
    }

    async fn runtime_status(
        &self,
        handle: &RuntimeHandle,
    ) -> layer3_adapter::Result<RuntimeStatus> {
        self.runtime.runtime_status(handle).await
    }

    async fn restore_and_reopen_batch(
        &self,
        handle: &RuntimeHandle,
        request: &RestoreAndReopenBatchRequest,
    ) -> layer3_adapter::Result<RestoreAndReopenBatchResponse> {
        self.calls.lock().unwrap().push(
            request
                .request
                .agents
                .iter()
                .map(|agent| {
                    (
                        agent.agent_id.as_str().to_owned(),
                        agent.conversation_id.to_string(),
                    )
                })
                .collect(),
        );
        let response = self
            .runtime
            .restore_and_reopen_batch(handle, request)
            .await?;
        if self.lose_reply {
            return Err(AdapterError::Unavailable(
                "fixture lost the reopen reply".into(),
            ));
        }
        Ok(response)
    }

    async fn fence_runtime_transition(
        &self,
        request: &RuntimeAdoptionRequest,
        permit: &RuntimeTransitionPermit,
    ) -> layer3_adapter::Result<()> {
        assert_eq!(request.handle, permit.runtime);
        assert_eq!(request.generation, self.source_generation);
        assert_eq!(permit.generation, self.source_generation);
        assert_eq!(permit.action, RuntimeTransitionAction::Resume);
        self.fenced.store(true, Ordering::SeqCst);
        Ok(())
    }

    async fn suspend_runtime_with_permit(
        &self,
        request: &RuntimeAdoptionRequest,
        permit: &RuntimeTransitionPermit,
    ) -> layer3_adapter::Result<()> {
        assert!(self.fenced.load(Ordering::SeqCst));
        assert_eq!(request.handle, permit.runtime);
        assert_eq!(request.generation, self.successor_generation);
        assert_eq!(permit.generation, self.successor_generation);
        assert_eq!(permit.action, RuntimeTransitionAction::Suspend);
        self.suspended.store(true, Ordering::SeqCst);
        Ok(())
    }

    async fn verify_suspended_runtime(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> layer3_adapter::Result<()> {
        assert!(self.fenced.load(Ordering::SeqCst));
        if request.generation != self.successor_generation || !self.suspended.load(Ordering::SeqCst)
        {
            return Err(AdapterError::Unavailable(
                "fixture successor has not stopped".into(),
            ));
        }
        self.checked_absence.store(true, Ordering::SeqCst);
        Ok(())
    }
}
