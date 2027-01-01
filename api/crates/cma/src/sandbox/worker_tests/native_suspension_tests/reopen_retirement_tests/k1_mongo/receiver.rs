use super::*;

pub(in crate::sandbox::worker_tests::native_suspension_tests::reopen_retirement_tests) struct ReopenReceiver
{
    pub(super) receiver: layer3_adapter::wire::v4::RuntimeIdentity,
    pub(super) calls: AtomicUsize,
    pub(super) provider: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>,
}

impl ReopenReceiver {
    pub(in crate::sandbox::worker_tests::native_suspension_tests::reopen_retirement_tests) fn new(
        receiver: layer3_adapter::wire::v4::RuntimeIdentity,
        provider: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>,
    ) -> Self {
        Self {
            receiver,
            calls: AtomicUsize::new(0),
            provider,
        }
    }
}

#[async_trait::async_trait]
impl SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes> for ReopenReceiver {
    fn capabilities(&self) -> layer3_adapter::AdapterCapabilities {
        Default::default()
    }

    async fn provision(
        &self,
        _: &layer3_adapter::SandboxSpec,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        panic!("retained reopen cannot allocate a replacement")
    }

    async fn teardown(&self, _: &RuntimeHandle) -> layer3_adapter::Result<()> {
        panic!("retained reopen cannot delete the original")
    }

    async fn resources(
        &self,
        _: &RuntimeHandle,
    ) -> layer3_adapter::Result<layer3_adapter::ResourceReading> {
        panic!("retained reopen does not use resource readings")
    }

    async fn reconnect_agent(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &layer3_adapter::AgentOpenRequest,
        _retained_settings: layer3_adapter::RetainedAgentSettings,
        _: &str,
        _: tokio::sync::mpsc::Sender<layer3_adapter::ConversationUpdate>,
    ) -> layer3_adapter::Result<layer3_adapter::ConversationChannel> {
        panic!("retained reopen must use the fenced batch")
    }

    async fn runtime_status(
        &self,
        _: &RuntimeHandle,
    ) -> layer3_adapter::Result<layer3_adapter::RuntimeStatus> {
        SandboxWorker::retained_reopen_fixture_runtime(self.receiver.clone(), false).status()
    }

    async fn prepare_runtime_transition(
        &self,
        request: &layer3_adapter::RuntimeAdoptionRequest,
        operation_id: &str,
        action: layer3_adapter::RuntimeTransitionAction,
    ) -> layer3_adapter::Result<layer3_adapter::RuntimeTransitionPermit> {
        self.provider
            .prepare_runtime_transition(request, operation_id, action)
            .await
    }

    async fn resume_runtime_with_permit(
        &self,
        source: &layer3_adapter::RuntimeAdoptionRequest,
        successor: &layer3_adapter::RuntimeProvisionRequest,
        permit: &layer3_adapter::RuntimeTransitionPermit,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        assert_eq!(
            permit.action,
            layer3_adapter::RuntimeTransitionAction::Resume
        );
        assert_eq!(permit.runtime, source.handle);
        assert_eq!(permit.generation, source.generation);
        assert_eq!(successor.generation, self.receiver.generation);
        assert!(successor.generation > source.generation);
        Ok(source.handle.clone())
    }

    async fn fence_runtime_transition(
        &self,
        source: &layer3_adapter::RuntimeAdoptionRequest,
        permit: &layer3_adapter::RuntimeTransitionPermit,
    ) -> layer3_adapter::Result<()> {
        self.provider.fence_runtime_transition(source, permit).await
    }

    async fn verify_suspended_runtime(
        &self,
        source: &layer3_adapter::RuntimeAdoptionRequest,
    ) -> layer3_adapter::Result<()> {
        self.provider.verify_suspended_runtime(source).await
    }

    async fn restore_and_reopen_batch(
        &self,
        _: &RuntimeHandle,
        request: &layer3_adapter::wire::v4::RestoreAndReopenBatchRequest,
    ) -> layer3_adapter::Result<layer3_adapter::wire::v4::RestoreAndReopenBatchResponse> {
        assert_eq!(request.provenance.as_ref().unwrap().runtime, self.receiver);
        assert_eq!(request.request.agents.len(), 1);
        self.calls.fetch_add(1, Ordering::SeqCst);
        Err(layer3_adapter::AdapterError::Rejected(
            "fixture retained conversation rejected".into(),
        ))
    }
}

pub(in crate::sandbox::worker_tests::native_suspension_tests) async fn reopen_worker(
    database: &mongodb::Database,
    store: &Arc<crate::store::MongoSandboxStore>,
    member: &str,
    adapter: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>,
) -> (
    Arc<SandboxWorker>,
    crate::sandbox::scoped_sandbox_effects::RetainedSandboxEffects,
) {
    use crate::sandbox::{
        funding::NoopFundingAdapter, native_image_update::NativeImageUpdate,
        scoped_sandbox_effects::RetainedSandboxEffects, worker::SandboxWorkerConfig,
    };
    use crate::store::MongoSandboxStore;

    let custody = Arc::new(
        MongoSandboxStore::retained_revive_fixture_custody(database.client(), database.name())
            .await,
    );
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let worker = SandboxWorker::new(
        harness.worker_dependencies(store.clone(), adapter.clone(), harness.credentials.clone()),
        SandboxWorkerConfig::new(member, "test", runtime_image(), harness.policy),
    );
    let effects = RetainedSandboxEffects {
        worker: Arc::downgrade(&worker),
        store: store.clone(),
        managed_credentials: None,
        credential_store: custody.clone(),
        image_update: NativeImageUpdate::new(
            store.clone(),
            adapter,
            Arc::new(NoopFundingAdapter),
            harness.credentials,
            custody,
            "test".into(),
        ),
    };
    (worker, effects)
}
