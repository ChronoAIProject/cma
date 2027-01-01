use super::*;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::sandbox::worker::lifecycle::native_pause_revive::RetainedReviveBatch;
use crate::sandbox::worker::lifecycle::reopen_owned::RetainedReopenBatch;
use crate::sandbox::worker::lifecycle::support::RetainedEffectError;
use crate::sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::retained_worker;
use crate::sandbox::worker_tests::lifecycle_queue_tests::retained_provider_fixture::{
    retained_dispatch_fixture_scope, retained_fixture_scope,
};
use crate::store::sandbox_maintenance::mongo_integration_tests::database;
use crate::store::MongoSandboxStore;
use futures_util::future::LocalBoxFuture;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, RuntimeBinding, Sandbox};
use layer3_adapter::wire::v4::{
    AgentReopenOutcome, Reopened, RestoreAndReopenBatchReceipt, RestoreAndReopenBatchRequest,
    RestoreAndReopenBatchResponse, RetainedDirectoryTombstone,
};
use layer3_adapter::{
    AdapterError, RuntimeAdoptionRequest, RuntimeHandle, RuntimeProvisionRequest, RuntimeStatus,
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
    let AdmittedRevive {
        admitted,
        lease,
        agent,
        tombstones,
        ctx,
    } = admitted_revive(&store).await;
    let source = admitted.retained_runtime_binding().unwrap();
    let mut runtime = ReviveRuntime::new(&admitted, ctx.runtime_generation);
    runtime.expected_tombstones = tombstones.clone();
    let runtime = Arc::new(runtime);
    let worker = retained_worker(store.clone(), runtime.clone()).await;
    let legs = ReviveLegs {
        store: &store,
        ctx: &ctx,
        worker: &worker,
        runtime: &runtime,
        admitted: &admitted,
        source,
        agent: &agent,
    };

    let (handle, observed) = single_resume_status(&legs).await;
    dispatched_publication(&legs, &lease, tombstones, &handle, &observed).await;
    client.database(&name).drop().await.unwrap();
}

/// The admitted Op 7 fixture and its claimed operation context.
struct AdmittedRevive {
    admitted: Sandbox,
    lease: ActiveOpLease,
    agent: Agent,
    tombstones: Vec<RetainedDirectoryTombstone>,
    ctx: OperationContext,
}

/// Admit the fixture in its own boxed poll, so the scenario's poll frame
/// keeps only the heap pointer while Mongo stages the Revive.
fn admitted_revive(store: &MongoSandboxStore) -> LocalBoxFuture<'_, AdmittedRevive> {
    Box::pin(admit_revive(store))
}

async fn admit_revive(store: &MongoSandboxStore) -> AdmittedRevive {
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
    AdmittedRevive {
        admitted,
        lease,
        agent,
        tombstones,
        ctx,
    }
}

/// Borrowed state of the admitted Revive read by the resume, dispatch and
/// publication legs.
struct ReviveLegs<'a> {
    store: &'a MongoSandboxStore,
    ctx: &'a OperationContext,
    worker: &'a SandboxWorker,
    runtime: &'a ReviveRuntime,
    admitted: &'a Sandbox,
    source: &'a RuntimeBinding,
    agent: &'a Agent,
}

/// Build the placed retained resume in this synchronous frame, so the status
/// phase's poll frame keeps only the heap pointer.
fn scoped_resume<'a>(
    legs: &'a ReviveLegs<'a>,
) -> LocalBoxFuture<'a, std::result::Result<(RuntimeHandle, RuntimeStatus), RetainedEffectError>> {
    Box::pin(retained_fixture_scope(
        legs.store,
        legs.ctx,
        "1",
        Box::pin(legs.worker.resume_retained_sandbox(
            legs.store,
            legs.ctx,
            legs.admitted,
            &legs.source.runtime_version,
            legs.ctx.runtime_generation,
            None,
        )),
    ))
}

/// Poll the resume and its pre-dispatch status assertions in a boxed phase
/// whose frame has returned before the dispatch begins.
fn single_resume_status<'a>(
    legs: &'a ReviveLegs<'a>,
) -> LocalBoxFuture<'a, (RuntimeHandle, RuntimeStatus)> {
    Box::pin(resume_reads_one_status(legs))
}

async fn resume_reads_one_status(legs: &ReviveLegs<'_>) -> (RuntimeHandle, RuntimeStatus) {
    let (store, runtime) = (legs.store, legs.runtime);
    let (handle, observed) = scoped_resume(legs).await.unwrap();
    assert_eq!(runtime.status_reads.load(Ordering::SeqCst), 1);
    assert_eq!(observed, runtime.status);
    assert_ne!(
        legs.source.boot_id.as_deref(),
        Some(observed.boot_id.as_str())
    );
    assert_eq!(
        store.get_sandbox(&legs.admitted.id).await.unwrap(),
        Some(legs.admitted.clone())
    );
    assert_eq!(runtime.batch_calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        store.get_agent(&legs.agent.id).await.unwrap(),
        Some(legs.agent.clone())
    );
    (handle, observed)
}

/// Build the placed batch dispatch in this synchronous frame, so the
/// publication phase's poll frame keeps only the heap pointer.
fn scoped_dispatch<'a>(
    legs: &'a ReviveLegs<'a>,
    handle: &'a RuntimeHandle,
    observed: &'a RuntimeStatus,
    batch: RetainedReopenBatch,
) -> LocalBoxFuture<'a, layer3_adapter::Result<RetainedReviveBatch>> {
    Box::pin(retained_dispatch_fixture_scope(
        legs.store,
        legs.ctx,
        Box::pin(legs.worker.dispatch_retained_reopen(
            legs.store,
            legs.ctx,
            legs.admitted,
            handle,
            observed,
            batch,
        )),
    ))
}

/// Build the receipt publication in this synchronous frame, so the
/// publication phase's poll frame keeps only the heap pointer.
fn published_revive<'a>(
    receipt: RetainedReviveBatch,
    legs: &'a ReviveLegs<'a>,
    now: i64,
    at: &'a str,
) -> LocalBoxFuture<'a, std::result::Result<Confirmed<()>, SandboxStoreError>> {
    Box::pin(receipt.publish(legs.store, legs.ctx, now, at))
}

/// Dispatch the batch built from the observed status and publish its receipt
/// in a boxed phase that starts after the status phase has returned.
fn dispatched_publication<'a>(
    legs: &'a ReviveLegs<'a>,
    lease: &'a ActiveOpLease,
    tombstones: Vec<RetainedDirectoryTombstone>,
    handle: &'a RuntimeHandle,
    observed: &'a RuntimeStatus,
) -> LocalBoxFuture<'a, ()> {
    Box::pin(dispatch_binds_observed_status(
        legs, lease, tombstones, handle, observed,
    ))
}

async fn dispatch_binds_observed_status(
    legs: &ReviveLegs<'_>,
    lease: &ActiveOpLease,
    tombstones: Vec<RetainedDirectoryTombstone>,
    handle: &RuntimeHandle,
    observed: &RuntimeStatus,
) {
    let (store, runtime) = (legs.store, legs.runtime);
    let now = store
        .sandbox_phases("reviving")
        .server_time_ms()
        .await
        .unwrap();
    let batch = SandboxWorker::retained_reopen_fixture_batch(
        lease,
        layer3_adapter::wire::v4::RuntimeIdentity {
            sandbox_id: observed.sandbox_id.clone(),
            generation: observed.generation,
            home_identity: observed.home_identity.clone(),
            boot_id: observed.boot_id.clone(),
        },
        legs.agent,
        tombstones,
        now,
    );
    let receipt = scoped_dispatch(legs, handle, observed, batch)
        .await
        .unwrap();
    assert_eq!(runtime.batch_calls.load(Ordering::SeqCst), 1);
    // One read bound the dispatched receiver; the receiver guard's second
    // read observed the same boot after the batch restored its credential.
    assert_eq!(runtime.reads_at_batch.load(Ordering::SeqCst), 1);
    assert_eq!(runtime.status_reads.load(Ordering::SeqCst), 2);
    assert_eq!(runtime.post_batch_reads.load(Ordering::SeqCst), 1);
    // The second read confirmed the same Sandbox, Home, boot and generation
    // with the credential ready, before publication.
    let mut ready = runtime.status.clone();
    ready.credential_ready = true;
    assert_eq!(*runtime.confirmed.lock().unwrap(), Some(ready));
    assert_eq!(
        store.get_sandbox(&legs.admitted.id).await.unwrap(),
        Some(legs.admitted.clone())
    );
    assert_eq!(
        published_revive(receipt, legs, now, &layer2_core::now_rfc3339())
            .await
            .unwrap(),
        Confirmed::Applied(())
    );
    let active = store.get_sandbox(&legs.admitted.id).await.unwrap().unwrap();
    assert_eq!(active.status, SandboxStatus::Active);
    let binding = active.runtime.as_ref().unwrap();
    assert_eq!(binding.boot_id.as_deref(), Some(observed.boot_id.as_str()));
    assert_eq!(binding.provision_generation, Some(observed.generation));
    assert_eq!(binding.runtime_version, legs.source.runtime_version);
    assert_eq!(binding.runtime_id, legs.source.runtime_id);
    assert_eq!(active.lifecycle.home, legs.admitted.lifecycle.home);
    assert!(active.credential.delivered);
    let ready = store.get_agent(&legs.agent.id).await.unwrap().unwrap();
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(
        ready.conversation.conversation_id,
        legs.agent.conversation.conversation_id
    );
    assert_eq!(
        ready.conversation.runtime_generation,
        binding.provision_generation
    );
}

pub(super) struct ReviveRuntime {
    status: RuntimeStatus,
    status_reads: AtomicUsize,
    batch_calls: AtomicUsize,
    /// Status reads completed when the batch was received.
    reads_at_batch: AtomicUsize,
    /// Status reads observed after the batch restored the credential.
    post_batch_reads: AtomicUsize,
    /// The successful batch completed credential restoration on this boot.
    credential_restored: AtomicBool,
    /// The status the receiver guard observed after the batch.
    confirmed: std::sync::Mutex<Option<RuntimeStatus>>,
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
            reads_at_batch: AtomicUsize::new(0),
            post_batch_reads: AtomicUsize::new(0),
            credential_restored: AtomicBool::new(false),
            confirmed: std::sync::Mutex::new(None),
            expected_tombstones: Vec::new(),
            lose_resume: AtomicBool::new(false),
            resumed: AtomicBool::new(false),
        }
    }
}

#[async_trait::async_trait]
impl SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes> for ReviveRuntime {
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
        _retained_settings: layer3_adapter::RetainedAgentSettings,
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
        let mut status = self.status.clone();
        if self.credential_restored.load(Ordering::SeqCst) {
            // Same boot and identity, now with its restored credential.
            self.post_batch_reads.fetch_add(1, Ordering::SeqCst);
            status.credential_ready = true;
            *self.confirmed.lock().unwrap() = Some(status.clone());
        }
        Ok(status)
    }

    async fn restore_and_reopen_batch(
        &self,
        _: &RuntimeHandle,
        request: &RestoreAndReopenBatchRequest,
    ) -> layer3_adapter::Result<RestoreAndReopenBatchResponse> {
        assert_eq!(self.status_reads.load(Ordering::SeqCst), 1);
        self.reads_at_batch
            .store(self.status_reads.load(Ordering::SeqCst), Ordering::SeqCst);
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
        let response = RestoreAndReopenBatchResponse::new(
            request.authority_fence,
            RestoreAndReopenBatchReceipt {
                rt_op_id: request.request.rt_op_id.clone(),
                agents,
            },
        );
        // The successful batch completes credential restoration on the same
        // boot, so later observations report the receiver credential ready.
        self.credential_restored.store(true, Ordering::SeqCst);
        Ok(response)
    }
}
