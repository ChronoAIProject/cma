use super::*;
use crate::sandbox::worker::fenced_timeout::Confirmed;
use crate::sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::retained_worker;
use crate::sandbox::worker_tests::lifecycle_queue_tests::retained_provider_fixture::{
    retained_dispatch_fixture_scope, retained_fixture_scope,
};
use crate::store::sandbox_maintenance::mongo_integration_tests::database;
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer3_adapter::wire::v4::{
    AgentReopenOutcome, Reopened, RestoreAndReopenBatchReceipt, RestoreAndReopenBatchRequest,
    RestoreAndReopenBatchResponse,
};
use layer3_adapter::{
    AdapterError, RuntimeAdoptionRequest, RuntimeProvisionRequest, RuntimeStatus,
    RuntimeTransitionAction, RuntimeTransitionPermit,
};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn native_resume_binds_the_single_fully_validated_recovery_status() {
    Box::pin(validated_recovery_status_scenario()).await;
}

async fn validated_recovery_status_scenario() {
    let (client, name, store) = database().await;
    let store = Arc::new(store);
    let at = layer2_core::now_rfc3339();
    let (admitted, lease, mut agent, _, tombstones) = store.admit_reopen_fixture(&at).await;
    agent.hydrate_operation_lease(Some(lease.clone()));
    let ctx = store
        .read_admitted_sandbox_operation(
            &admitted.id,
            layer2_core::sandbox_shard_id(admitted.id.as_str()),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ctx.lease, lease);
    assert_eq!(ctx.lease.op_kind, MajorOpKind::ReviveSandbox);
    assert_eq!(ctx.lease.phase, OpExecPhase::Executing);
    let source = admitted.retained_runtime_binding().unwrap();
    let mut runtime = ReviveRuntime::new(&admitted, ctx.runtime_generation);
    runtime.expected_tombstones = tombstones.clone();
    let runtime = Arc::new(runtime);
    let worker = retained_worker(store.clone(), runtime.clone()).await;

    let (handle, observed) = retained_fixture_scope(
        &store,
        &ctx,
        "1",
        worker.resume_retained_sandbox(
            &store,
            &ctx,
            &admitted,
            &source.runtime_version,
            ctx.runtime_generation,
            None,
        ),
    )
    .await
    .unwrap();
    assert_eq!(runtime.status_reads.load(Ordering::SeqCst), 1);
    assert_eq!(observed, runtime.status);
    assert_ne!(source.boot_id.as_deref(), Some(observed.boot_id.as_str()));
    assert_eq!(
        store.get_sandbox(&admitted.id).await.unwrap(),
        Some(admitted.clone())
    );
    assert_eq!(runtime.batch_calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        store.get_agent(&agent.id).await.unwrap(),
        Some(agent.clone())
    );

    let now = store
        .sandbox_phases("reviving")
        .server_time_ms()
        .await
        .unwrap();
    let batch = SandboxWorker::retained_reopen_fixture_batch(
        &lease,
        layer3_adapter::wire::v4::RuntimeIdentity {
            sandbox_id: observed.sandbox_id.clone(),
            generation: observed.generation,
            home_identity: observed.home_identity.clone(),
            boot_id: observed.boot_id.clone(),
        },
        &agent,
        tombstones,
        now,
    );
    let receipt = retained_dispatch_fixture_scope(
        &store,
        &ctx,
        worker.dispatch_retained_reopen(&store, &ctx, &admitted, &handle, &observed, batch),
    )
    .await
    .unwrap();
    assert_eq!(runtime.batch_calls.load(Ordering::SeqCst), 1);
    assert_eq!(runtime.status_reads.load(Ordering::SeqCst), 1);
    assert_eq!(
        store.get_sandbox(&admitted.id).await.unwrap(),
        Some(admitted.clone())
    );
    assert_eq!(
        receipt
            .publish(&store, &ctx, now, &layer2_core::now_rfc3339())
            .await
            .unwrap(),
        Confirmed::Applied(())
    );
    let active = store.get_sandbox(&admitted.id).await.unwrap().unwrap();
    assert_eq!(active.status, SandboxStatus::Active);
    let binding = active.runtime.as_ref().unwrap();
    assert_eq!(binding.boot_id.as_deref(), Some(observed.boot_id.as_str()));
    assert_eq!(binding.provision_generation, Some(observed.generation));
    assert_eq!(binding.runtime_version, source.runtime_version);
    assert_eq!(binding.runtime_id, source.runtime_id);
    assert_eq!(active.lifecycle.home, admitted.lifecycle.home);
    assert!(active.credential.delivered);
    let ready = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(
        ready.conversation.conversation_id,
        agent.conversation.conversation_id
    );
    assert_eq!(
        ready.conversation.runtime_generation,
        binding.provision_generation
    );
    client.database(&name).drop().await.unwrap();
}

pub(super) struct ReviveRuntime {
    status: RuntimeStatus,
    status_reads: AtomicUsize,
    batch_calls: AtomicUsize,
    expected_tombstones: Vec<layer3_adapter::wire::v4::RetainedDirectoryTombstone>,
    pub(super) lose_resume: AtomicBool,
    pub(super) resumed: AtomicBool,
}

impl ReviveRuntime {
    pub(super) fn new(parent: &Sandbox, generation: u64) -> Self {
        Self {
            status: serde_json::from_value(serde_json::json!({
                "sandbox_id": parent.id.as_str(),
                "generation": generation,
                "home_identity": &parent.retained_home_recovery().unwrap().home_identity,
                "boot_id": "b".repeat(32),
                "installation_ready": true,
                "credential_ready": false,
                "restore_pending": false,
                "agent_processes": 0,
            }))
            .unwrap(),
            status_reads: AtomicUsize::new(0),
            batch_calls: AtomicUsize::new(0),
            expected_tombstones: Vec::new(),
            lose_resume: AtomicBool::new(false),
            resumed: AtomicBool::new(false),
        }
    }
}

#[async_trait::async_trait]
impl SandboxAdapter for ReviveRuntime {
    fn capabilities(&self) -> layer3_adapter::AdapterCapabilities {
        Default::default()
    }

    async fn provision(
        &self,
        _: &layer3_adapter::SandboxSpec,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        panic!("Revive must retain its provider object")
    }

    async fn reconnect_agent(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &layer3_adapter::AgentOpenRequest,
        _: &str,
        _: tokio::sync::mpsc::Sender<layer3_adapter::ConversationUpdate>,
    ) -> layer3_adapter::Result<layer3_adapter::ConversationChannel> {
        panic!("Revive must reopen in the retained batch")
    }

    async fn resources(
        &self,
        _: &RuntimeHandle,
    ) -> layer3_adapter::Result<layer3_adapter::ResourceReading> {
        panic!("resource usage is not lifecycle authority")
    }

    async fn teardown(&self, _: &RuntimeHandle) -> layer3_adapter::Result<()> {
        panic!("Revive must keep its retained Home")
    }

    async fn prepare_runtime_transition(
        &self,
        request: &RuntimeAdoptionRequest,
        operation_id: &str,
        action: RuntimeTransitionAction,
    ) -> layer3_adapter::Result<RuntimeTransitionPermit> {
        let home = request.spec.home_volume.as_ref().unwrap();
        assert_eq!(home.identity().unwrap(), self.status.home_identity);
        assert_eq!(action, RuntimeTransitionAction::Resume);
        Ok(RuntimeTransitionPermit {
            runtime: request.handle.clone(),
            generation: request.generation,
            controller_uid: home
                .receipt
                .native_authority
                .as_ref()
                .unwrap()
                .sandbox_uid
                .clone(),
            resource_version: "1".into(),
            operation_id: operation_id.into(),
            action,
        })
    }

    async fn resume_runtime_with_permit(
        &self,
        previous: &RuntimeAdoptionRequest,
        successor: &RuntimeProvisionRequest,
        permit: &RuntimeTransitionPermit,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        assert_eq!(permit.runtime, previous.handle);
        assert_eq!(permit.generation, previous.generation);
        assert_eq!(permit.action, RuntimeTransitionAction::Resume);
        assert_eq!(successor.generation, self.status.generation);
        assert_eq!(successor.spec.runtime_image, previous.spec.runtime_image);
        assert_eq!(successor.spec.home_volume, previous.spec.home_volume);
        self.resumed.store(true, Ordering::SeqCst);
        if self.lose_resume.swap(false, Ordering::SeqCst) {
            return Err(AdapterError::Unavailable(
                "fixture lost the retained resume reply".into(),
            ));
        }
        Ok(previous.handle.clone())
    }

    async fn runtime_status(&self, _: &RuntimeHandle) -> layer3_adapter::Result<RuntimeStatus> {
        assert!(self.resumed.load(Ordering::SeqCst));
        self.status_reads.fetch_add(1, Ordering::SeqCst);
        Ok(self.status.clone())
    }

    async fn restore_and_reopen_batch(
        &self,
        _: &RuntimeHandle,
        request: &RestoreAndReopenBatchRequest,
    ) -> layer3_adapter::Result<RestoreAndReopenBatchResponse> {
        assert_eq!(self.status_reads.load(Ordering::SeqCst), 1);
        let identity = &request.provenance.as_ref().unwrap().runtime;
        assert_eq!(identity.sandbox_id, self.status.sandbox_id);
        assert_eq!(identity.boot_id, self.status.boot_id);
        assert_eq!(identity.generation, self.status.generation);
        assert_eq!(identity.home_identity, self.status.home_identity);
        assert_eq!(
            request.request.pending_dir_tombstones,
            self.expected_tombstones
        );
        self.batch_calls.fetch_add(1, Ordering::SeqCst);
        let agents = request
            .request
            .agents
            .iter()
            .map(|agent| {
                AgentReopenOutcome::Reopened(Reopened {
                    agent_id: agent.agent_id.clone(),
                    conversation_id: agent.conversation_id.clone(),
                })
            })
            .collect();
        Ok(RestoreAndReopenBatchResponse::new(
            request.authority_fence,
            RestoreAndReopenBatchReceipt {
                rt_op_id: request.request.rt_op_id.clone(),
                agents,
            },
        ))
    }
}
