use super::*;
use crate::sandbox::credential::tests::RoutedCredentialProvider;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext, PhaseBError};
use crate::sandbox::worker::native_create::ColdCreateReceipt;
use crate::sandbox::worker_tests::native_suspension_tests::runtime_image as fixture_image;
use crate::store::{DefaultProfileSpec, MongoProfileStore, MongoSandboxCredentialStore};
use layer2_core::profiles::{ProfileCapacityBounds, ThinkingEffort};
use layer2_core::sandbox::store::{SandboxAdmission, SandboxAdmissionName, SandboxAdmissionStore};
use layer2_core::sandbox::SandboxHome;
use layer3_adapter::hosted::HostedBackend;
use mongodb::bson::doc;

pub(super) fn cold_home_adapter(harness: &Harness, homes: Arc<Homes>) -> Arc<dyn SandboxAdapter> {
    let mut spec = CodexSandboxSpec::default();
    spec.deployment.image.uri = fixture_image();
    Arc::new(CodexAdapter::with_backend(harness.backend.clone(), spec).with_home_volumes(homes))
}

pub(super) struct ColdHomeFixture {
    pub(super) database: mongodb::Database,
    pub(super) store: Arc<MongoSandboxStore>,
    custody: Arc<MongoSandboxCredentialStore>,
    pub(super) provider: RoutedCredentialProvider,
    pub(super) harness: Harness,
    pub(super) homes: Arc<Homes>,
    pub(super) adapter: Arc<dyn SandboxAdapter>,
    pub(super) claim: OperationContext,
}

impl ColdHomeFixture {
    pub(super) async fn new(commands: Vec<String>) -> Self {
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
        let mut seed = harness.create().await;
        // The routed issuer fixture grants this synthetic service.
        seed.credential.reaches = vec![ServiceId::new("service-a")];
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
        let adapter = cold_home_adapter(&harness, homes.clone());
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
                fixture_image(),
                self.harness.policy.clone(),
            )
            .with_home_policy(Some(home_policy())),
        )
    }

    pub(super) async fn create(
        &self,
        claim: &OperationContext,
    ) -> Result<ColdCreateReceipt, PhaseBError> {
        self.worker(claim)
            .execute_cold_create_in_fixture_scope(
                &self.store,
                Some(self.provider.controller.as_ref()),
                &self.custody,
                claim,
            )
            .await
    }

    pub(super) async fn publish(
        &self,
        claim: &OperationContext,
        receipt: ColdCreateReceipt,
    ) -> Sandbox {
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

    pub(super) async fn parent(&self) -> Sandbox {
        self.store
            .get_sandbox(&self.claim.sandbox_id)
            .await
            .unwrap()
            .unwrap()
    }
}

pub(super) async fn lost_allocation_response() {
    use crate::sandbox::SandboxCredentialCustody;

    let fixture = ColdHomeFixture::new(vec!["install-once".into()]).await;
    let backend = &fixture.harness.backend;
    backend.record_credential_requests();
    fixture.homes.lose_response.store(true, Ordering::SeqCst);
    fixture.homes.block_prepare.store(true, Ordering::SeqCst);
    let claim = &fixture.claim;
    let (result, minted) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(fixture.create(claim), async {
            fixture.homes.entered.notified().await;
            let material = loop {
                if let Some(material) = fixture.custody.get(&claim.sandbox_id, 1).await.unwrap() {
                    break material;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            };
            assert_eq!(fixture.provider.mint_requests().len(), 1);
            let waiting = fixture.parent().await;
            assert_eq!(waiting.in_flight_operation(), Some(&claim.lease));
            assert!(waiting.lifecycle.home.as_ref().unwrap().receipt.is_none());
            assert!(waiting.runtime.is_none());
            assert!(!waiting.credential.delivered);
            assert!(backend.inventory().await.unwrap().is_empty());
            assert!(backend.bootstrap_requests().is_empty());
            fixture.homes.resume.notify_one();
            material
        })
    })
    .await
    .expect("mint must complete while Home allocation is still blocked");
    assert!(matches!(result, Err(PhaseBError::RetryAfter(_))));
    let interrupted = fixture.parent().await;
    assert_eq!(interrupted.status, SandboxStatus::Provisioning);
    assert!(interrupted
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .receipt
        .is_none());
    assert!(interrupted.runtime.is_none());
    assert!(!interrupted.credential.delivered);
    assert!(backend.bootstrap_requests().is_empty());
    let disks = fixture.homes.inventory().await.unwrap();
    let [disk] = disks.as_slice() else {
        panic!("expected a single allocated disk after the lost reply");
    };
    assert_eq!(interrupted.lifecycle.home.unwrap().request, disk.request);

    let phases = fixture.store.sandbox_phases("provisioning");
    let server_now = phases.server_time_ms().await.unwrap();
    assert_eq!(
        fixture
            .database
            .collection::<mongodb::bson::Document>("sandboxes")
            .update_one(
                doc! {"_id": claim.sandbox_id.as_str(), "op_lease.op_id": &claim.lease.op_id},
                doc! {"$set": {"op_lease.lease_until_ms": server_now - 1}},
            )
            .await
            .unwrap()
            .matched_count,
        1
    );
    let expired = fixture
        .store
        .read_admitted_sandbox_operation(
            &claim.sandbox_id,
            layer2_core::sandbox_shard_id(claim.sandbox_id.as_str()),
        )
        .await
        .unwrap()
        .unwrap();
    let Confirmed::Applied(successor) = phases
        .claim_expired_operation(&expired, "replacement", claim.owner_epoch + 1)
        .await
        .unwrap()
    else {
        panic!("the replacement must take over the expired Create");
    };
    assert_eq!(successor.lease.op_id, claim.lease.op_id);
    assert_eq!(successor.lease.originating_fence(), claim.lease.op_fence);
    assert!(successor.lease.op_fence > claim.lease.op_fence);

    let mints = fixture.provider.mint_requests();
    backend.lose_next_response(WireOperation::RuntimeStatus);
    assert!(matches!(
        fixture.create(&successor).await,
        Err(PhaseBError::RetryAfter(_))
    ));
    let unconfirmed = fixture.parent().await;
    assert_eq!(
        unconfirmed
            .lifecycle
            .home
            .as_ref()
            .unwrap()
            .attachment()
            .as_ref(),
        Some(disk)
    );
    assert!(unconfirmed.runtime.is_none());
    assert!(!unconfirmed.credential.delivered);
    let inventory = backend.inventory().await.unwrap();
    let [runtime] = inventory.as_slice() else {
        panic!("expected one runtime awaiting boot confirmation");
    };
    let before_bootstrap = backend.snapshot(&runtime.handle).await.unwrap();
    assert!(before_bootstrap.workspaces.is_empty());
    assert!(!before_bootstrap.credential_delivered);
    assert!(backend.bootstrap_requests().is_empty());

    let receipt = fixture.create(&successor).await.unwrap();
    assert_eq!(receipt.bootstrap.receipt.install_commands.len(), 1);
    let active = fixture.publish(&successor, receipt).await;
    let binding = active.runtime.as_ref().unwrap();
    assert_eq!(binding.runtime_id, runtime.handle.0);
    let calls = backend.bootstrap_requests();
    let [(install_handle, bootstrap)] = calls.as_slice() else {
        panic!("expected a single install and credential delivery");
    };
    let provenance = bootstrap.provenance.as_ref().unwrap();
    assert_eq!(install_handle, &runtime.handle);
    assert_eq!(bootstrap.authority_fence, successor.lease.op_fence);
    assert_eq!(provenance.originating_fence, claim.lease.op_fence);
    assert_eq!(provenance.runtime.home_identity, disk.identity().unwrap());
    assert_eq!(
        Some(provenance.runtime.boot_id.as_str()),
        binding.boot_id.as_deref()
    );
    assert_eq!(
        Some(provenance.runtime.generation),
        binding.provision_generation
    );
    assert_eq!(active.credential.current.as_ref(), Some(&minted.authority));
    assert!(active.credential.delivered);
    assert_eq!(fixture.provider.mint_requests(), mints);
    assert_eq!(
        active.lifecycle.home.unwrap().attachment().as_ref(),
        Some(disk)
    );
    assert_eq!(fixture.homes.prepare_calls.load(Ordering::SeqCst), 2);
    assert_eq!(fixture.homes.inventory().await.unwrap(), disks);
    assert_eq!(backend.inventory().await.unwrap(), inventory);
    let snapshot = backend.snapshot(&runtime.handle).await.unwrap();
    assert_eq!(snapshot.request.volumes.len(), 3);
    assert!(snapshot.credential_delivered);
    fixture.database.drop().await.unwrap();
}
