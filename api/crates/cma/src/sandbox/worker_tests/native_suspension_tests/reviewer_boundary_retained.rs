use super::recovery_tests::after_durable_boundary;
use super::*;
use crate::sandbox::runtime_mapping::sandbox_spec;
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::{RuntimeBinding, SandboxHome};
use layer3_adapter::hosted::{
    HostedAgentOpenSettings, HostedBackend, HostedMutation, HostedMutationReceipt,
};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::{RequestFrame, ResponseFrame};
use layer3_adapter::{
    AgentSlot, ConversationChannel, ConversationUpdate, HomeVolumeAttachment, HomeVolumeReceipt,
    HomeVolumeRequest, HomeVolumeScope, HomeVolumeStore, RuntimeObservation,
    RuntimeProvisionRequest,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::mpsc;

struct RetainedHomeStore(HomeVolumeAttachment);

#[async_trait::async_trait]
impl HomeVolumeStore for RetainedHomeStore {
    fn allocation_scope(&self) -> Option<HomeVolumeScope> {
        self.0.request.scope.clone()
    }

    async fn inventory(&self) -> layer3_adapter::Result<Vec<HomeVolumeAttachment>> {
        Ok(vec![self.0.clone()])
    }

    async fn prepare(
        &self,
        request: &HomeVolumeRequest,
    ) -> layer3_adapter::Result<HomeVolumeReceipt> {
        assert_eq!(*request, self.0.request);
        Ok(self.0.receipt.clone())
    }

    async fn verify(&self, attachment: &HomeVolumeAttachment) -> layer3_adapter::Result<()> {
        assert_eq!(attachment, &self.0);
        Ok(())
    }

    async fn remove(
        &self,
        _: &HomeVolumeRequest,
        _: Option<&HomeVolumeReceipt>,
    ) -> layer3_adapter::Result<()> {
        Ok(())
    }
}

struct MongoRetainedFixture {
    database: mongodb::Database,
    store: Arc<MongoSandboxStore>,
    harness: Harness,
    backend: NativeBackend,
    homes: Arc<RetainedHomeStore>,
}

impl MongoRetainedFixture {
    async fn active() -> (Self, Sandbox, SystemTime) {
        let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
        let store = Arc::new(store);
        let mut harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
        let backend = NativeBackend::new(harness.backend.clone());
        backend
            .retirement_records
            .store
            .set(harness.store.clone())
            .ok()
            .unwrap();
        let mut active = harness.create().await;
        let mut home = SandboxHome::reserve(&active.id, home_tests::home_policy()).unwrap();
        home.request.scope = Some(
            HomeVolumeScope::from_authority("kubernetes-pvc-v1", &["local", "runtime", "test"])
                .unwrap(),
        );
        home.bind(HomeVolumeReceipt {
            volume_id: home.request.volume_id.clone(),
            request_sha256: home.request.computed_sha256(),
            storage_reference: "fixture-home".into(),
            storage_generation: "original-disk".into(),
            native_authority: None,
        })
        .unwrap();
        let attachment = home.attachment().unwrap();
        let homes = Arc::new(RetainedHomeStore(attachment));
        active.lifecycle.home = Some(Box::new(home));
        active.credential = MongoSandboxStore::retained_pause_fixture_sandbox().credential;
        let mut config = CodexSandboxSpec::default();
        config.deployment.image.uri = runtime_image();
        let adapter: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>> = Arc::new(
            CodexAdapter::with_backend(backend.clone(), config).with_home_volumes(homes.clone()),
        );
        let handle = adapter
            .provision_runtime(&RuntimeProvisionRequest::new(
                1,
                sandbox_spec(&active, "test").unwrap(),
            ))
            .await
            .unwrap();
        let status = adapter.runtime_status(&handle).await.unwrap();
        let now = SystemTime::now();
        let at = rfc3339_at(now);
        active.runtime = Some(RuntimeBinding {
            runtime_id: handle.0.clone(),
            runtime_version: runtime_image(),
            boot_id: Some(status.boot_id),
            provision_generation: Some(1),
            bound_at: at.clone(),
        });
        active.lifecycle.runtime_generation_high_water = 1;
        active.status = SandboxStatus::Active;
        active.work.settle(at.clone());
        active.updated_at = at;
        active.validate().unwrap();
        store.create_sandbox(active.clone()).await.unwrap();
        harness.adapter = adapter;
        crate::sandbox::runtime_attachment::adopt_bound_runtime(
            harness.adapter.as_ref(),
            &active,
            "test",
        )
        .await
        .unwrap();
        (
            Self {
                database,
                store,
                harness,
                backend,
                homes,
            },
            active,
            now,
        )
    }

    async fn prepare_agent(
        &self,
        active: &Sandbox,
        now: SystemTime,
    ) -> layer2_core::sandbox::Agent {
        let mut agent = lifecycle_queue_tests::ready_agent(active, now);
        agent.conversation.runtime_generation =
            active.runtime.as_ref().unwrap().provision_generation;
        self.store
            .insert_retained_history_fixture(&mut agent, &rfc3339_at(now))
            .await;
        self.store.get_agent(&agent.id).await.unwrap().unwrap()
    }

    fn adapter(&self) -> Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>> {
        let mut config = CodexSandboxSpec::default();
        config.deployment.image.uri = runtime_image();
        Arc::new(
            CodexAdapter::with_backend(self.backend.clone(), config)
                .with_home_volumes(self.homes.clone()),
        )
    }

    async fn stored(&self, id: &SandboxId) -> Sandbox {
        self.store.get_sandbox(id).await.unwrap().unwrap()
    }

    async fn finish(self) {
        self.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn future_durable_timestamp_holds_retained_home_loss() {
    let (fixture, mut active, _) = MongoRetainedFixture::active().await;
    let revision = active.revision;
    active.revision += 1;
    active.updated_at = rfc3339_at(SystemTime::now() + Duration::from_secs(3));
    active.validate().unwrap();
    fixture
        .store
        .save_sandbox(revision, active.clone())
        .await
        .unwrap();
    let started = SystemTime::now();
    let agent = fixture.prepare_agent(&active, started).await;
    let backend = RetainedBoundaryProbe {
        inner: fixture.backend.clone(),
        store: fixture.store.clone(),
        agent,
        calls: Arc::new(AtomicUsize::new(0)),
    };
    let mut config = CodexSandboxSpec::default();
    config.deployment.image.uri = runtime_image();
    let adapter = Arc::new(
        CodexAdapter::with_backend(backend, config).with_home_volumes(fixture.homes.clone()),
    );
    SandboxReconciler::new(
        fixture.store.clone(),
        adapter,
        Arc::new(fixture.harness.policy.clone()),
        "test".into(),
    )
    .initialize(started)
    .await
    .unwrap();
    let current = fixture.stored(&active.id).await;
    assert_eq!(current.status, SandboxStatus::Active);
    assert_eq!(current.runtime, active.runtime);
    assert_eq!(current.lifecycle.home, active.lifecycle.home);
    fixture.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn newer_agent_after_pending_snapshot_holds_retained_home_loss() {
    let (fixture, active, _) = MongoRetainedFixture::active().await;
    let started = after_durable_boundary(&active).await;
    let agent = fixture.prepare_agent(&active, started).await;
    let backend = RetainedBoundaryProbe {
        inner: fixture.backend.clone(),
        store: fixture.store.clone(),
        agent,
        calls: Arc::new(AtomicUsize::new(0)),
    };
    let mut config = CodexSandboxSpec::default();
    config.deployment.image.uri = runtime_image();
    let adapter = Arc::new(
        CodexAdapter::with_backend(backend, config).with_home_volumes(fixture.homes.clone()),
    );
    SandboxReconciler::new(
        fixture.store.clone(),
        adapter,
        Arc::new(fixture.harness.policy.clone()),
        "test".into(),
    )
    .initialize(started)
    .await
    .unwrap();
    let current = fixture.stored(&active.id).await;
    assert_eq!(current.status, SandboxStatus::Active);
    assert_eq!(current.runtime, active.runtime);
    assert_eq!(current.lifecycle.home, active.lifecycle.home);
    fixture.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn fresh_retained_home_loss_still_recovers_after_old_boundary() {
    let (fixture, active, now) = MongoRetainedFixture::active().await;
    let agent = fixture.prepare_agent(&active, now).await;
    let after_durable = stamp_time(&active.updated_at).max(stamp_time(&agent.updated_at))
        + Duration::from_millis(10);
    if let Ok(delay) = after_durable.duration_since(SystemTime::now()) {
        tokio::time::sleep(delay).await;
    }
    fixture.backend.restart_process().await;
    SandboxReconciler::new(
        fixture.store.clone(),
        fixture.adapter(),
        Arc::new(fixture.harness.policy.clone()),
        "test".into(),
    )
    .initialize(SystemTime::UNIX_EPOCH)
    .await
    .unwrap();
    let current = fixture.stored(&active.id).await;
    assert_eq!(current.status, SandboxStatus::Reviving);
    assert_eq!(current.lifecycle.home, active.lifecycle.home);
    assert_eq!(
        current.lifecycle.suspended_runtime.as_deref(),
        active.runtime.as_ref()
    );
    assert!(current.runtime.is_none());
    let recovered = fixture.store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(recovered.id, agent.id);
    assert_eq!(
        recovered.conversation.conversation_id,
        agent.conversation.conversation_id
    );
    fixture.finish().await;
}

struct RetainedBoundaryProbe {
    inner: NativeBackend,
    store: Arc<MongoSandboxStore>,
    agent: layer2_core::sandbox::Agent,
    calls: Arc<AtomicUsize>,
}

#[async_trait::async_trait]
impl HostedBackend for RetainedBoundaryProbe {
    async fn provision(
        &self,
        request: ProviderSandboxRequest,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        self.inner.provision(request).await
    }

    async fn inventory(&self) -> layer3_adapter::Result<Vec<RuntimeObservation>> {
        let nth = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        let mut snapshot = self.inner.inventory().await?;
        for observed in &mut snapshot {
            observed.lifecycle.state = "pending".into();
        }
        if nth == 2 {
            tokio::time::sleep(Duration::from_millis(1_100)).await;
            let mut newer = self.agent.clone();
            newer.revision += 1;
            newer.updated_at = rfc3339_at(SystemTime::now());
            self.store
                .save_agent(self.agent.revision, newer)
                .await
                .unwrap();
        }
        Ok(snapshot)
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
        slot: &AgentSlot,
        authority_fence: u64,
        conversation: &str,
        worktree: &str,
        settings: HostedAgentOpenSettings,
        updates: mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<ConversationChannel> {
        self.inner
            .attach_agent(
                handle,
                slot,
                authority_fence,
                conversation,
                worktree,
                settings,
                updates,
            )
            .await
    }

    async fn teardown(&self, handle: &RuntimeHandle) -> layer3_adapter::Result<()> {
        self.inner.teardown(handle).await
    }
}
