use super::fenced::MongoReconciliation;
use super::*;

use layer3_adapter::hosted::{
    HostedAgentOpenSettings, HostedBackend, HostedMutation, HostedMutationReceipt,
};
use layer3_adapter::provider::ProviderSandboxRequest;
use layer3_adapter::wire::ResponseFrame;
use layer3_adapter::{ConversationChannel, ConversationUpdate, RuntimeObservation};
use layer3_adapter::{HomeVolumeAttachment, HomeVolumeReceipt, HomeVolumeRequest, HomeVolumeStore};
use tokio::sync::mpsc;

#[derive(Default)]
pub(super) struct RetainedHomes(pub(super) Mutex<Vec<HomeVolumeAttachment>>);

impl RetainedHomes {
    pub(super) fn retained_home(&self, id: &SandboxId) -> layer2_core::sandbox::SandboxHome {
        let mut home =
            layer2_core::sandbox::SandboxHome::reserve(id, home_tests::home_policy()).unwrap();
        home.request.scope = Some(
            layer3_adapter::HomeVolumeScope::from_authority(
                "fixture-storage",
                &["fixture-controller"],
            )
            .unwrap(),
        );
        home.bind(HomeVolumeReceipt {
            volume_id: home.request.volume_id.clone(),
            request_sha256: home.request.computed_sha256(),
            storage_reference: format!("fixture-{}", home.request.volume_id.replace('_', "-")),
            storage_generation: "original-generation".into(),
            native_authority: None,
        })
        .unwrap();
        self.0.lock().unwrap().push(home.attachment().unwrap());
        home
    }
}

impl MongoReconciliation {
    pub(super) async fn provision_next(
        &self,
        sandbox: &Sandbox,
        adapter: &dyn SandboxAdapter,
    ) -> (layer2_core::sandbox::SandboxHome, RuntimeHandle) {
        let home = self.homes.retained_home(&sandbox.id);
        let mut spec = sandbox_spec(sandbox, "test").unwrap();
        spec.home_volume = Some(Box::new(home.attachment().unwrap()));
        let request = layer3_adapter::RuntimeProvisionRequest::new(2, spec);
        let handle = adapter.provision_runtime(&request).await.unwrap();
        (home, handle)
    }

    pub(super) async fn ready_successor(
        &self,
        sandbox: &mut Sandbox,
        old: &RuntimeHandle,
    ) -> RuntimeHandle {
        let adapter = self.harness.adapter.as_ref();
        let (home, handle) = self.provision_next(sandbox, adapter).await;
        let (_, mut request) = self
            .harness
            .backend
            .bootstrap_requests()
            .into_iter()
            .find(|(runtime, _)| runtime == old)
            .unwrap();
        let status = adapter.runtime_status(&handle).await.unwrap();
        assert_eq!(status.generation, 2);
        assert_ne!(&handle, old);
        let lease = layer2_core::sandbox::lifecycle::ActiveOpLease::successor(
            None,
            format!("fixture-generation-2:{}", sandbox.id),
            MajorOpKind::ProvisionSandbox,
            "fixture-worker".into(),
            layer2_core::seconds_from_rfc3339(&sandbox.updated_at).unwrap() as i64 * 1_000,
        )
        .unwrap();
        request.request.rt_op_id = lease
            .effect_keys(sandbox.id.as_str())
            .supervisor_operation_key("bootstrap-runtime")
            .to_string();
        let identity = &mut request.provenance.as_mut().unwrap().runtime;
        identity.generation = status.generation;
        identity.home_identity = home.attachment().unwrap().identity().unwrap();
        identity.boot_id = status.boot_id.clone();
        adapter.bootstrap_runtime(&handle, &request).await.unwrap();
        let status = adapter.runtime_status(&handle).await.unwrap();
        assert!(status.installation_ready && status.credential_ready);
        sandbox.lifecycle.home = Some(Box::new(home));
        let binding = sandbox.runtime.as_mut().unwrap();
        binding.runtime_id = handle.0.clone();
        binding.provision_generation = Some(status.generation);
        binding.boot_id = Some(status.boot_id);
        sandbox.lifecycle.runtime_generation_high_water = status.generation;
        handle
    }
}

pub(super) async fn exercise_live_inactivity_policy() {
    use crate::sandbox::worker_tests::native_suspension_tests::{
        runtime_image, FencedNativeFixture,
    };
    use layer2_core::sandbox::store::{AgentLogStore, AgentStore};
    use layer2_core::sandbox::AgentLogKind;
    use layer2_core::{ActivityService, PlatformSettingsService, PlatformSettingsStore};

    let fixture = FencedNativeFixture::new().await;
    let image = runtime_image();
    let created = fixture.create_without_bootstrap_agents().await;
    let active = fixture
        .drive(&created.id, SandboxStatus::Active, &image)
        .await;
    let now = SystemTime::now();
    assert!(active
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .native_pool
        .as_ref()
        .unwrap()
        .claim
        .is_some());
    let mut agent = lifecycle_queue_tests::ready_agent(&active, now);
    agent.conversation.runtime_generation = active.runtime.as_ref().unwrap().provision_generation;
    fixture.store.create_agent(agent.clone()).await.unwrap();
    fixture
        .store
        .append_agent_log(
            &agent.id,
            rfc3339_at(now),
            AgentLogKind::ConversationOpened {
                conversation_id: agent.conversation.conversation_id.clone().unwrap(),
                runtime_generation: agent.conversation.runtime_generation.unwrap(),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        fixture
            .store
            .get_agent(&agent.id)
            .await
            .unwrap()
            .unwrap()
            .conversation
            .last_seq,
        1
    );
    let database = fixture.database();
    let config = crate::config::configured_fixture(&[("CHRONO_SANDBOX_IMAGE", &image)]).unwrap();
    let stores = crate::store::MongoStores::open(
        database.client().clone(),
        database.name(),
        &config.deployment_id,
        &config.auth_encryption_key,
        config.activity_retention,
        Arc::new(crate::store::RetiredCheckpointStorage),
        (&config.runtime.sandbox_image, None),
    )
    .await
    .unwrap();
    let initial = stores.settings.read().await.unwrap();
    let mut settings = initial.settings;
    settings.inactivity.auto_pause_enabled = true;
    settings.inactivity.pause_after_seconds = 900;
    settings.inactivity.grace_started_at = Some(rfc3339_at(now - Duration::from_secs(3600)));
    let initial = stores
        .settings
        .replace(initial.revision, &settings)
        .await
        .unwrap();
    let policy = Arc::new(crate::sandbox::LiveSandboxPolicy::new(
        Arc::new(PlatformSettingsService::new(
            stores.settings.clone(),
            ActivityService::new(stores.activity.clone()),
        )),
        fixture.policy().baseline_services,
    ));
    assert_eq!(
        policy
            .current_sandbox_policy()
            .await
            .unwrap()
            .inactivity_pause_after_seconds,
        900
    );
    let reconciler = SandboxReconciler::new(
        fixture.store.clone(),
        fixture.adapter(&image),
        policy.clone(),
        "test".into(),
    );
    assert!(reconciler
        .run_due(now + Duration::from_secs(800))
        .await
        .unwrap());
    assert_eq!(
        fixture.stored(&active.id).await.status,
        SandboxStatus::Active
    );
    settings.inactivity.pause_after_seconds = 600;
    let updated = stores
        .settings
        .replace(initial.revision, &settings)
        .await
        .unwrap();
    assert_eq!(updated.revision, initial.revision + 1);
    assert_eq!(
        policy
            .current_sandbox_policy()
            .await
            .unwrap()
            .inactivity_pause_after_seconds,
        600
    );
    assert!(reconciler
        .run_due(now + Duration::from_secs(800))
        .await
        .unwrap());
    let pausing = fixture.stored(&active.id).await;
    assert_eq!(pausing.status, SandboxStatus::Pausing);
    assert!(pausing
        .lifecycle
        .paused_notice
        .unwrap()
        .contains("10 minutes"));
    fixture.finish().await;
}

pub(super) async fn adopted_status(
    adapter: &dyn SandboxAdapter,
    sandbox: &Sandbox,
) -> layer3_adapter::RuntimeStatus {
    let binding = sandbox.runtime.as_ref().unwrap();
    let handle = RuntimeHandle::new(binding.runtime_id.clone());
    let adoption = layer3_adapter::RuntimeAdoptionRequest::new(
        binding.provision_generation.unwrap(),
        handle.clone(),
        sandbox_spec(sandbox, "test").unwrap(),
    )
    .with_expected_image(&binding.runtime_version);
    assert!(adapter.adopt_runtime(&adoption).await.unwrap().is_some());
    adapter.runtime_status(&handle).await.unwrap()
}

#[async_trait::async_trait]
impl HomeVolumeStore for RetainedHomes {
    fn allocation_scope(&self) -> Option<layer3_adapter::HomeVolumeScope> {
        Some(
            layer3_adapter::HomeVolumeScope::from_authority(
                "fixture-storage",
                &["fixture-controller"],
            )
            .unwrap(),
        )
    }

    async fn inventory(&self) -> layer3_adapter::Result<Vec<HomeVolumeAttachment>> {
        Ok(self.0.lock().unwrap().clone())
    }

    async fn prepare(&self, _: &HomeVolumeRequest) -> layer3_adapter::Result<HomeVolumeReceipt> {
        panic!("the fixture must reuse its retained home")
    }

    async fn verify(&self, home: &HomeVolumeAttachment) -> layer3_adapter::Result<()> {
        assert!(self.0.lock().unwrap().contains(home));
        Ok(())
    }

    async fn remove(
        &self,
        _: &HomeVolumeRequest,
        _: Option<&HomeVolumeReceipt>,
    ) -> layer3_adapter::Result<()> {
        panic!("reconciliation must preserve the retained home")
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
    let adapter: Arc<dyn SandboxAdapter> = Arc::new(
        CodexAdapter::with_backend(backend, CodexSandboxSpec::default())
            .with_home_volumes(fixture.homes.clone()),
    );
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
    let adapter = Arc::new(
        CodexAdapter::with_backend(backend, CodexSandboxSpec::default())
            .with_home_volumes(fixture.homes.clone()),
    );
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
    let (mut active, now) = fixture.active_snapshot().await;
    let mut spec = sandbox_spec(&active, "test").unwrap();
    let other_id = SandboxId("sbx_other".into());
    spec.sandbox_id = other_id.to_string();
    spec.home_volume = Some(Box::new(
        fixture.homes.retained_home(&other_id).attachment().unwrap(),
    ));
    let other = harness.adapter.provision(&spec).await.unwrap();
    active.runtime.as_mut().unwrap().runtime_id = other.0.clone();
    fixture.seed(&active).await;
    assert!(fixture
        .reconciler(fixture.adapter(&pinned_runtime_image()))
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
