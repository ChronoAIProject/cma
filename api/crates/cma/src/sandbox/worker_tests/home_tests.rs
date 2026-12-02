use super::*;
use crate::sandbox::credential::tests::RoutedCredentialProvider;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::sandbox::worker::native_create::ColdCreateReceipt;
use crate::store::{
    DefaultProfileSpec, MongoProfileStore, MongoSandboxCredentialStore, MongoSandboxStore,
};
use layer2_core::profiles::{ProfileCapacityBounds, ThinkingEffort};
use layer2_core::sandbox::store::{SandboxAdmission, SandboxAdmissionName, SandboxAdmissionStore};
use layer2_core::sandbox::SandboxHome;
use layer3_adapter::{
    AdapterError, HomeVolumeAttachment, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeRequest,
    HomeVolumeStore,
};

pub(super) fn home_policy() -> HomeVolumePolicy {
    HomeVolumePolicy {
        mode: Default::default(),
        storage_class: "storage".into(),
        capacity_gib: 64,
        template_name: "seed".into(),
        template_generation: "seed-generation".into(),
    }
}

pub(super) struct Homes {
    authority: Arc<dyn SandboxStore>,
    backend: InMemoryHostedBackend,
    scope: layer3_adapter::HomeVolumeScope,
    disks: Mutex<BTreeMap<String, HomeVolumeAttachment>>,
    prepare_calls: AtomicUsize,
    lose_response: AtomicBool,
    block_prepare: AtomicBool,
    entered: Notify,
    resume: Notify,
}

impl Homes {
    pub(super) fn lose_disk(&self) {
        self.disks.lock().unwrap().clear();
    }
    pub(super) fn new(harness: &Harness) -> Arc<Self> {
        Self::for_cluster(harness, "local")
    }
    fn for_cluster(harness: &Harness, cluster: &str) -> Arc<Self> {
        Self::with_authority(harness, cluster, harness.store.clone())
    }

    fn with_authority(
        harness: &Harness,
        cluster: &str,
        authority: Arc<dyn SandboxStore>,
    ) -> Arc<Self> {
        Arc::new(Self {
            scope: layer3_adapter::HomeVolumeScope::from_authority(
                "kubernetes-pvc-v1",
                &[cluster, "runtime", "deployment"],
            )
            .unwrap(),
            authority,
            backend: harness.backend.clone(),
            disks: Mutex::new(BTreeMap::new()),
            prepare_calls: AtomicUsize::new(0),
            lose_response: AtomicBool::new(false),
            block_prepare: AtomicBool::new(false),
            entered: Notify::new(),
            resume: Notify::new(),
        })
    }
}

struct ColdHomeFixture {
    database: mongodb::Database,
    store: Arc<MongoSandboxStore>,
    custody: Arc<MongoSandboxCredentialStore>,
    provider: RoutedCredentialProvider,
    harness: Harness,
    homes: Arc<Homes>,
    adapter: Arc<dyn SandboxAdapter>,
    claim: OperationContext,
}

impl ColdHomeFixture {
    async fn new(commands: Vec<String>) -> Self {
        let (client, name, store) =
            crate::store::sandbox_maintenance::mongo_integration_tests::database().await;
        let database = client.database(&name);
        let profiles = MongoProfileStore::open(&client, &name).await.unwrap();
        profiles
            .seed_default_profiles(
                &DefaultProfileSpec {
                    cpu_millis: 1_000,
                    memory_mib: 1_024,
                    agent_model: "fixture-model".into(),
                    agent_effort: ThinkingEffort::High,
                },
                ProfileCapacityBounds {
                    min_cpu_millis: 100,
                    max_cpu_millis: 8_000,
                    min_memory_mib: 128,
                    max_memory_mib: 16_384,
                },
                &[],
            )
            .await
            .unwrap();
        store.install_sandbox_admission_routing_fixture().unwrap();
        let harness = Harness::new(commands, 0, Duration::from_secs(60)).await;
        let seed = harness.create().await;
        let id = seed.id.clone();
        let name = SandboxAdmissionName::Allocate(seed.name.clone());
        store
            .admit_sandbox(
                SandboxAdmission::new(seed, name, 1, layer2_core::now_rfc3339()).unwrap(),
            )
            .await
            .unwrap();
        let claim = store
            .read_admitted_sandbox_operation(&id, layer2_core::sandbox_shard_id(id.as_str()))
            .await
            .unwrap()
            .unwrap();
        let store = Arc::new(store);
        let custody = Arc::new(store.create_credential_custody_fixture().await);
        let provider = RoutedCredentialProvider::new(custody.clone()).await;
        let homes = Homes::with_authority(&harness, "local", store.clone());
        let adapter = adapter(&harness, homes.clone());
        // The in-memory provider has no cluster router. Persist the routing
        // fixture under the real Create lease before exercising storage.
        assert_eq!(
            store.begin_cold_create_allocation(&claim).await.unwrap(),
            cma_am_mongo_primitives::guarded::TransitionOutcome::Applied
        );
        let mut parent = store.read_executing_create(&claim).await.unwrap().unwrap();
        let revision = parent.revision;
        let home = SandboxHome {
            request: HomeVolumeRequest {
                scope: Some(homes.scope.clone()),
                volume_id: format!(
                    "home_{}",
                    claim.keys().supervisor_operation_key("home-allocation")
                ),
                sandbox_id: parent.id.to_string(),
                policy: home_policy(),
            },
            receipt: None,
            released: false,
            native_pool: None,
        };
        parent.lifecycle.home = Some(Box::new(home));
        parent.revision += 1;
        assert_eq!(
            store
                .save_cold_create_progress(&claim, revision, &parent)
                .await
                .unwrap(),
            cma_am_mongo_primitives::guarded::TransitionOutcome::Applied
        );
        Self {
            database,
            store,
            custody,
            provider,
            harness,
            homes,
            adapter,
            claim,
        }
    }

    fn worker(&self, claim: &OperationContext) -> Arc<SandboxWorker> {
        SandboxWorker::new(
            self.harness.worker_dependencies(
                self.store.clone(),
                self.adapter.clone(),
                self.provider.controller.clone(),
            ),
            SandboxWorkerConfig::new(
                &claim.lease.owner_member,
                "test",
                runtime_image(),
                self.harness.policy.clone(),
            )
            .with_home_policy(Some(home_policy())),
        )
    }

    async fn create(
        &self,
        claim: &OperationContext,
    ) -> Result<ColdCreateReceipt, crate::sandbox::worker::fenced_timeout::PhaseBError> {
        self.worker(claim)
            .execute_cold_create_in_fixture_scope(
                &self.store,
                Some(self.provider.controller.as_ref()),
                &self.custody,
                claim,
            )
            .await
    }

    async fn publish(&self, claim: &OperationContext, receipt: ColdCreateReceipt) -> Sandbox {
        assert_eq!(
            self.store
                .commit_cold_create(claim, &self.custody, receipt, &layer2_core::now_rfc3339())
                .await
                .unwrap(),
            Confirmed::Applied(())
        );
        let active = self.parent().await;
        assert_eq!(active.status, SandboxStatus::Active);
        active
    }

    async fn parent(&self) -> Sandbox {
        self.store
            .get_sandbox(&self.claim.sandbox_id)
            .await
            .unwrap()
            .unwrap()
    }
}

#[async_trait::async_trait]
impl HomeVolumeStore for Homes {
    fn allocation_scope(&self) -> Option<layer3_adapter::HomeVolumeScope> {
        Some(self.scope.clone())
    }
    async fn inventory(&self) -> layer3_adapter::Result<Vec<HomeVolumeAttachment>> {
        Ok(self.disks.lock().unwrap().values().cloned().collect())
    }
    async fn prepare(
        &self,
        request: &HomeVolumeRequest,
    ) -> layer3_adapter::Result<HomeVolumeReceipt> {
        let stored = self
            .authority
            .get_sandbox(&SandboxId(request.sandbox_id.clone()))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            stored.lifecycle.home.as_ref().unwrap().request,
            *request,
            "home intent must be durable before allocation"
        );
        assert!(stored.lifecycle.home.as_ref().unwrap().receipt.is_none());
        self.prepare_calls.fetch_add(1, Ordering::SeqCst);
        if self.block_prepare.swap(false, Ordering::SeqCst) {
            self.entered.notify_one();
            self.resume.notified().await;
        }
        let attachment = HomeVolumeAttachment {
            request: request.clone(),
            receipt: HomeVolumeReceipt {
                native_authority: None,
                volume_id: request.volume_id.clone(),
                request_sha256: request.computed_sha256(),
                storage_reference: "fixture-home".into(),
                storage_generation: "original-disk".into(),
            },
        };
        let receipt = self
            .disks
            .lock()
            .unwrap()
            .entry(request.volume_id.clone())
            .or_insert(attachment)
            .receipt
            .clone();
        if self.lose_response.swap(false, Ordering::SeqCst) {
            return Err(AdapterError::Unavailable(
                "allocated but response was lost".into(),
            ));
        }
        Ok(receipt)
    }
    async fn verify(&self, attachment: &HomeVolumeAttachment) -> layer3_adapter::Result<()> {
        let stored = self
            .authority
            .get_sandbox(&SandboxId(attachment.request.sandbox_id.clone()))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            stored
                .lifecycle
                .home
                .as_ref()
                .unwrap()
                .attachment()
                .as_ref(),
            Some(attachment),
            "receipt must be durable before mounting or credentials"
        );
        if self
            .disks
            .lock()
            .unwrap()
            .get(&attachment.request.volume_id)
            == Some(attachment)
        {
            Ok(())
        } else {
            Err(AdapterError::Rejected("original disk is missing".into()))
        }
    }
    async fn remove(
        &self,
        request: &HomeVolumeRequest,
        receipt: Option<&HomeVolumeReceipt>,
    ) -> layer3_adapter::Result<()> {
        use layer3_adapter::hosted::HostedBackend;
        assert!(
            self.backend
                .inventory()
                .await
                .unwrap()
                .iter()
                .all(|row| row.sandbox_id != request.sandbox_id),
            "disk must remain until its runtime is gone"
        );
        let mut disks = self.disks.lock().unwrap();
        if let Some(disk) = disks.get(&request.volume_id) {
            assert_eq!(disk.request, *request);
            if let Some(receipt) = receipt {
                assert_eq!(disk.receipt, *receipt);
            }
        }
        disks.remove(&request.volume_id);
        Ok(())
    }
}

pub(super) fn adapter(harness: &Harness, homes: Arc<Homes>) -> Arc<dyn SandboxAdapter> {
    Arc::new(
        CodexAdapter::with_backend(harness.backend.clone(), CodexSandboxSpec::default())
            .with_home_volumes(homes),
    )
}

pub(super) fn worker(harness: &Harness, homes: Arc<Homes>, holder: &str) -> Arc<SandboxWorker> {
    worker_with_adapter(harness, adapter(harness, homes), holder)
}

fn worker_with_adapter(
    harness: &Harness,
    adapter: Arc<dyn SandboxAdapter>,
    holder: &str,
) -> Arc<SandboxWorker> {
    worker_with_image(harness, adapter, holder, runtime_image())
}

pub(super) fn worker_with_image(
    harness: &Harness,
    adapter: Arc<dyn SandboxAdapter>,
    holder: &str,
    runtime_image: String,
) -> Arc<SandboxWorker> {
    SandboxWorker::new(
        SandboxWorkerDependencies {
            store: harness.store.clone(),
            adapter,
            credentials: harness.credentials.clone(),
            workspaces: Arc::new(WorkspaceRecorder {
                actions: harness.actions.clone(),
            }),
            registry: harness.registry.clone(),
            updates: DurableAgentUpdateRecorder::new(harness.store.clone()),
            operations: AgentOperationService::new(harness.store.clone(), harness.registry.clone()),
        },
        SandboxWorkerConfig::new(holder, "test", runtime_image, harness.policy.clone())
            .with_home_policy(Some(home_policy())),
    )
}

#[tokio::test]
async fn lost_allocation_response_restarts_with_the_same_disk_before_install_or_credentials() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let created = harness.create().await;
    let now = start_time(&created);
    let homes = Homes::new(&harness);
    homes.lose_response.store(true, Ordering::SeqCst);
    worker(&harness, homes.clone(), "first")
        .run_one(&created.id, now)
        .await
        .unwrap();
    let interrupted = harness.stored(&created.id).await;
    assert_eq!(interrupted.status, SandboxStatus::Provisioning);
    assert!(interrupted
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .receipt
        .is_none());
    assert!(harness.actions.snapshot().is_empty());
    let disk = homes.inventory().await.unwrap().pop().unwrap();
    let restarted = worker(&harness, homes.clone(), "restarted");
    for _ in 0..5 {
        restarted
            .run_one(&created.id, now + Duration::from_secs(31))
            .await
            .unwrap();
    }
    let active = harness.stored(&created.id).await;
    assert_eq!(active.status, SandboxStatus::Active);
    assert_eq!(
        active.lifecycle.home.unwrap().attachment(),
        Some(disk.clone())
    );
    assert_eq!(homes.prepare_calls.load(Ordering::SeqCst), 2);
    assert_eq!(homes.inventory().await.unwrap(), [disk]);
    let snapshot = harness
        .backend
        .snapshot(&RuntimeHandle::new(&active.runtime.unwrap().runtime_id))
        .await
        .unwrap();
    assert_eq!(snapshot.request.volumes.len(), 3);
    assert!(snapshot.credential_delivered);
}

#[tokio::test]
async fn deletion_wins_a_delayed_allocation_and_reconciliation_releases_its_late_disk() {
    let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
    let created = harness.create().await;
    let now = start_time(&created);
    let homes = Homes::new(&harness);
    homes.block_prepare.store(true, Ordering::SeqCst);
    let slow = worker(&harness, homes.clone(), "slow");
    let id = created.id.clone();
    let job = tokio::spawn(async move { slow.run_one(&id, now).await });
    tokio::time::timeout(Duration::from_secs(2), homes.entered.notified())
        .await
        .unwrap();
    harness
        .service
        .delete(
            &caller("owner", [Capability::DeleteOwnSandbox]),
            &created.id,
        )
        .await
        .unwrap();
    let deleting = worker(&harness, homes.clone(), "deleting");
    for _ in 0..4 {
        deleting
            .run_one(&created.id, now + Duration::from_secs(1))
            .await
            .unwrap();
    }
    let retired = harness.stored(&created.id).await;
    assert_eq!(retired.status, SandboxStatus::Retired);
    assert!(retired.lifecycle.home.as_ref().unwrap().released);
    homes.resume.notify_one();
    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(2), job)
            .await
            .unwrap()
            .unwrap(),
        Err(SandboxStoreError::Conflict)
    ));
    assert_eq!(homes.inventory().await.unwrap().len(), 1);
    crate::sandbox::reconciliation::SandboxReconciler::new(
        harness.store.clone(),
        adapter(&harness, homes.clone()),
        Arc::new(harness.policy.clone()),
        "test".into(),
    )
    .initialize(now + Duration::from_secs(2))
    .await
    .unwrap();
    assert!(homes.inventory().await.unwrap().is_empty());
    assert_eq!(harness.stored(&created.id).await, retired);
    assert!(harness
        .actions
        .snapshot()
        .iter()
        .all(|action| !action.starts_with("mint:")));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn process_identity_is_recorded_before_install_and_changed_process_cannot_receive_credentials(
) {
    let fixture = ColdHomeFixture::new(Vec::new()).await;
    let (_, workspace, _) = fixture
        .store
        .read_cold_create_workspace(&fixture.claim)
        .await
        .unwrap()
        .unwrap();
    fixture.harness.backend.record_credential_requests();
    fixture
        .harness
        .backend
        .refuse_next_workspace_initialization(workspace.as_str(), "repository_ref_not_found");
    assert!(fixture.create(&fixture.claim).await.is_err());
    let stored = fixture.parent().await;
    let binding = stored.runtime.as_ref().unwrap();
    assert_eq!(
        binding.provision_generation,
        Some(fixture.claim.runtime_generation)
    );
    assert!(binding.valid_boot_id());
    assert_eq!(stored.status, SandboxStatus::Provisioning);
    assert_eq!(stored.in_flight_operation(), Some(&fixture.claim.lease));
    assert_eq!(fixture.claim.lease.op_kind, MajorOpKind::ProvisionSandbox);
    assert!(!stored.credential.delivered);
    let handle = RuntimeHandle::new(&binding.runtime_id);
    crate::sandbox::runtime_attachment::adopt_bound_runtime(
        fixture.adapter.as_ref(),
        &stored,
        "test",
    )
    .await
    .unwrap();
    let before = fixture.adapter.runtime_status(&handle).await.unwrap();
    assert_eq!(binding.boot_id.as_deref(), Some(before.boot_id.as_str()));
    assert_eq!(before.generation, fixture.claim.runtime_generation);
    assert!(!before.installation_ready);
    assert!(!before.credential_ready);
    let initial_calls = fixture.harness.backend.bootstrap_requests();
    let [(original_runtime, original)] = initial_calls.as_slice() else {
        panic!("expected one Bootstrap on the recorded boot");
    };
    assert_eq!(original_runtime, &handle);
    assert_eq!(
        original.provenance.as_ref().unwrap().runtime.boot_id,
        before.boot_id
    );
    assert_eq!(
        original.provenance.as_ref().unwrap().runtime.generation,
        before.generation
    );
    fixture
        .harness
        .backend
        .restart_persistent_process(&handle)
        .await
        .unwrap();
    assert!(fixture.adapter.runtime_inventory().await.unwrap()[0]
        .lifecycle
        .is_running());
    let changed = fixture.adapter.runtime_status(&handle).await.unwrap();
    assert_ne!(changed.boot_id, before.boot_id);
    assert!(matches!(
        crate::sandbox::runtime_attachment::adopt_bound_runtime(
            fixture.adapter.as_ref(),
            &stored,
            "test"
        )
        .await,
        Err(AdapterError::Unavailable(_))
    ));
    let mints = fixture.provider.mint_requests();
    assert!(fixture.create(&fixture.claim).await.is_err());
    assert_eq!(fixture.parent().await, stored);
    assert_eq!(fixture.harness.backend.bootstrap_requests(), initial_calls);
    assert_eq!(fixture.provider.mint_requests(), mints);
    assert!(
        !fixture
            .harness
            .backend
            .snapshot(&handle)
            .await
            .unwrap()
            .credential_delivered
    );
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn control_plane_restart_adopts_exact_persistent_process_and_status_failure_preserves_authority(
) {
    let fixture = ColdHomeFixture::new(Vec::new()).await;
    let receipt = fixture.create(&fixture.claim).await.unwrap();
    let active = fixture.publish(&fixture.claim, receipt).await;
    let replacement_store = Arc::new(
        MongoSandboxStore::open(fixture.database.client(), fixture.database.name())
            .await
            .unwrap(),
    );
    let replacement = adapter(&fixture.harness, fixture.homes.clone());
    let reconciler = crate::sandbox::reconciliation::SandboxReconciler::new(
        replacement_store.clone(),
        replacement.clone(),
        Arc::new(fixture.harness.policy.clone()),
        "test".into(),
    );
    let now = SystemTime::now();
    reconciler.initialize(now).await.unwrap();
    assert_eq!(
        replacement_store.get_sandbox(&active.id).await.unwrap(),
        Some(active.clone())
    );
    let binding = active.runtime.as_ref().unwrap();
    let handle = RuntimeHandle::new(&binding.runtime_id);
    let adopted = crate::sandbox::runtime_attachment::adopt_bound_runtime(
        replacement.as_ref(),
        &active,
        "test",
    )
    .await
    .unwrap();
    assert_eq!(adopted, handle);
    let observed = replacement.runtime_status(&handle).await.unwrap();
    assert_eq!(Some(observed.generation), binding.provision_generation);
    assert_eq!(Some(observed.boot_id), binding.boot_id);
    fixture.harness.backend.fail_next(
        WireOperation::RuntimeStatus,
        "observation_failed",
        "status could not be read",
    );
    assert!(reconciler.initialize(now).await.is_err());
    assert_eq!(
        replacement_store.get_sandbox(&active.id).await.unwrap(),
        Some(active)
    );
    let inventory = replacement.runtime_inventory().await.unwrap();
    assert_eq!(inventory.len(), 1);
    assert_eq!(inventory[0].handle, handle);
    fixture.database.drop().await.unwrap();
}

#[path = "home_routing_tests.rs"]
mod routing;
