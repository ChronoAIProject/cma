use super::super::harness::fenced_mongo::{Fixture, LeaseTiming};
use super::*;
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::RuntimeBinding;

use layer3_adapter::hosted::{
    HostedAgentOpenSettings, HostedBackend, HostedMutation, HostedMutationReceipt,
};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::ResponseFrame;
use layer3_adapter::{ConversationChannel, ConversationUpdate, RuntimeObservation};
use tokio::sync::mpsc;

pub(super) struct MongoReconciliation {
    fixture: Fixture,
    pub(super) harness: Harness,
    pub(super) store: Arc<MongoSandboxStore>,
}

impl MongoReconciliation {
    pub(super) async fn open() -> Self {
        let fixture = Fixture::open("CHRONO_TEST_MONGODB_URI", LeaseTiming::ActiveBudget).await;
        fixture
            .rows
            .delete_one(mongodb::bson::doc! {"_id": fixture.ctx.resource_id()})
            .await
            .unwrap();
        let store = Arc::new(fixture.store.clone());
        store.install_sandbox_admission_routing_fixture().unwrap();
        let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
        Self {
            fixture,
            harness,
            store,
        }
    }

    pub(super) async fn active(&self) -> (Sandbox, SystemTime) {
        let mut sandbox = self.harness.create().await;
        let now = SystemTime::now();
        let handle = self
            .harness
            .adapter
            .provision_runtime(&layer3_adapter::RuntimeProvisionRequest::new(
                1,
                sandbox_spec(&sandbox, "test").unwrap(),
            ))
            .await
            .unwrap();
        let material = self
            .harness
            .credentials
            .issue(&sandbox, 1, now)
            .await
            .unwrap();
        sandbox.status = SandboxStatus::Active;
        sandbox.credential.key_generation = 1;
        sandbox.credential.delivered = true;
        sandbox.credential.current = Some(material.authority);
        sandbox.runtime = Some(RuntimeBinding {
            runtime_id: handle.0,
            runtime_version: runtime_image(),
            provision_generation: Some(1),
            boot_id: None,
            bound_at: rfc3339_at(now),
        });
        sandbox.lifecycle.runtime_generation_high_water = 1;
        sandbox.hydrate_operation_lease(None);
        sandbox.work = SandboxWorkState::settled(rfc3339_at(now));
        sandbox.updated_at = rfc3339_at(now);
        sandbox.last_activity_at = rfc3339_at(now);
        sandbox.revision = 1;
        self.store.create_sandbox(sandbox.clone()).await.unwrap();
        assert_eq!(self.stored(&sandbox.id).await, sandbox);
        (sandbox, now)
    }

    pub(super) async fn stored(&self, id: &SandboxId) -> Sandbox {
        self.store.get_sandbox(id).await.unwrap().unwrap()
    }

    pub(super) fn reconciler(&self, adapter: Arc<dyn SandboxAdapter>) -> SandboxReconciler {
        SandboxReconciler::new(
            self.store.clone(),
            adapter,
            Arc::new(self.harness.policy.clone()),
            "test".into(),
        )
    }

    pub(super) async fn close(self) {
        self.fixture.drop_database().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn stale_inventory_is_refetched_before_declaring_a_bound_runtime_missing() {
    let fixture = MongoReconciliation::open().await;
    let harness = &fixture.harness;
    let (active, now) = fixture.active().await;
    let backend = InventoryProbe::new(harness.backend.clone(), vec![Ok(Vec::new())]);
    let calls = backend.calls.clone();
    let adapter: Arc<dyn SandboxAdapter> = Arc::new(CodexAdapter::with_backend(
        backend,
        CodexSandboxSpec::default(),
    ));
    fixture
        .reconciler(adapter.clone())
        .initialize(now)
        .await
        .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(fixture.stored(&active.id).await, active);
    adapter
        .resources(&RuntimeHandle(active.runtime.unwrap().runtime_id))
        .await
        .unwrap();
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn incomplete_provider_inventory_cannot_recover_or_reclaim_anything() {
    let fixture = MongoReconciliation::open().await;
    let harness = &fixture.harness;
    let (active, now) = fixture.active().await;
    let backend = InventoryProbe::new(
        harness.backend.clone(),
        vec![Err(layer3_adapter::AdapterError::Unavailable(
            "inventory page unavailable".into(),
        ))],
    );
    let adapter = Arc::new(CodexAdapter::with_backend(
        backend,
        CodexSandboxSpec::default(),
    ));
    assert!(fixture.reconciler(adapter).initialize(now).await.is_err());
    assert_eq!(fixture.stored(&active.id).await, active);
    assert_eq!(harness.adapter.runtime_inventory().await.unwrap().len(), 1);
    fixture.close().await;
}

#[tokio::test]
async fn incomplete_database_authority_cannot_reclaim_provider_only_runtimes() {
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let created = harness.create().await;
    let mut spec = sandbox_spec(&created, "test").unwrap();
    spec.sandbox_id = "sbx_orphan".into();
    let orphan = harness.adapter.provision(&spec).await.unwrap();
    let mut corrupt = created.clone();
    corrupt.revision += 1;
    corrupt.work.next_fence = 0;
    harness
        .store
        .save_sandbox(created.revision, corrupt.clone())
        .await
        .unwrap();
    assert!(reconciler(&harness, fresh_adapter(&harness, None))
        .initialize(start_time(&created))
        .await
        .is_err());
    assert!(harness.backend.snapshot(&orphan).await.is_ok());
    assert_eq!(harness.stored(&created.id).await, corrupt);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn bound_runtime_with_conflicting_sandbox_identity_is_not_adopted_or_reclaimed() {
    let fixture = MongoReconciliation::open().await;
    let harness = &fixture.harness;
    let (mut active, now) = fixture.active().await;
    let mut spec = sandbox_spec(&active, "test").unwrap();
    spec.sandbox_id = "sbx_other".into();
    let other = harness.adapter.provision(&spec).await.unwrap();
    let revision = active.revision;
    active.runtime.as_mut().unwrap().runtime_id = other.0.clone();
    active.revision += 1;
    fixture
        .store
        .save_sandbox(revision, active.clone())
        .await
        .unwrap();
    assert!(fixture
        .reconciler(fresh_adapter(harness, None))
        .initialize(now)
        .await
        .is_err());
    assert_eq!(fixture.stored(&active.id).await, active);
    assert!(harness.backend.snapshot(&other).await.is_ok());
    fixture.close().await;
}

#[tokio::test]
async fn periodic_reconciliation_exits_on_shutdown() {
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let (shutdown, signal) = tokio::sync::watch::channel(false);
    let activity = crate::worker_supervision::Workers::new().get("sandbox_reconciliation");
    let task =
        reconciler(&harness, fresh_adapter(&harness, None)).spawn_supervised(signal, activity);
    shutdown.send(true).unwrap();
    task.await.unwrap();
}

pub(in crate::sandbox::worker_tests) struct InventoryProbe {
    inner: InMemoryHostedBackend,
    replies: Mutex<VecDeque<layer3_adapter::Result<Vec<RuntimeObservation>>>>,
    calls: Arc<AtomicUsize>,
}

impl InventoryProbe {
    pub(in crate::sandbox::worker_tests) fn new(
        inner: InMemoryHostedBackend,
        replies: Vec<layer3_adapter::Result<Vec<RuntimeObservation>>>,
    ) -> Self {
        Self {
            inner,
            replies: Mutex::new(replies.into()),
            calls: Arc::new(AtomicUsize::new(0)),
        }
    }
}

#[async_trait::async_trait]
impl HostedBackend for InventoryProbe {
    async fn provision(
        &self,
        request: ProviderSandboxRequest,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        self.inner.provision(request).await
    }

    async fn inventory(&self) -> layer3_adapter::Result<Vec<RuntimeObservation>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let reply = self.replies.lock().unwrap().pop_front();
        match reply {
            Some(reply) => reply,
            None => self.inner.inventory().await,
        }
    }

    async fn adopt(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
    ) -> layer3_adapter::Result<Option<RuntimeObservation>> {
        self.inner.adopt(handle, request).await
    }

    async fn reclaim(&self, observation: &RuntimeObservation) -> layer3_adapter::Result<()> {
        self.inner.reclaim(observation).await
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

    async fn attach_agent(
        &self,
        handle: &RuntimeHandle,
        slot: &layer3_adapter::AgentSlot,
        authority_fence: u64,
        conversation: &str,
        cwd: &str,
        settings: HostedAgentOpenSettings,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<ConversationChannel> {
        self.inner
            .attach_agent(
                handle,
                slot,
                authority_fence,
                conversation,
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
