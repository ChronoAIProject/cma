use super::*;
use crate::sandbox::credential::tests::RoutedCredentialProvider;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext, PhaseBError};
use crate::sandbox::worker::native_create::ColdCreateReceipt;
use crate::sandbox::worker_tests::native_suspension_tests::runtime_image as fixture_image;
use crate::store::{DefaultProfileSpec, MongoProfileStore, MongoSandboxCredentialStore};
use layer2_core::profiles::PublicValueTestScanner;
use layer2_core::profiles::{ProfileCapacityBounds, ThinkingEffort};
use layer2_core::sandbox::store::{SandboxAdmission, SandboxAdmissionName, SandboxAdmissionStore};
use layer2_core::sandbox::SandboxHome;

pub(super) fn cold_home_adapter(harness: &Harness, homes: Arc<Homes>) -> Arc<dyn SandboxAdapter> {
    let mut spec = CodexSandboxSpec::default();
    spec.deployment.image.uri = fixture_image();
    Arc::new(CodexAdapter::with_backend(harness.backend.clone(), spec).with_home_volumes(homes))
}

pub(super) struct ColdHomeFixture {
    pub(super) database: mongodb::Database,
    pub(super) store: Arc<MongoSandboxStore>,
    pub(super) custody: Arc<MongoSandboxCredentialStore>,
    pub(super) provider: RoutedCredentialProvider,
    pub(super) harness: Harness,
    pub(super) homes: Arc<Homes>,
    pub(super) adapter: Arc<dyn SandboxAdapter>,
    pub(super) claim: OperationContext,
}

impl ColdHomeFixture {
    pub(super) async fn new(commands: Vec<String>) -> Self {
        Self::with_dispatch(commands, false).await
    }

    pub(super) async fn with_dispatch(commands: Vec<String>, journaled: bool) -> Self {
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
                &PublicValueTestScanner([]),
            )
            .await
            .unwrap();
        store.install_sandbox_admission_routing_fixture().unwrap();
        let harness = Harness::new(commands, 0, Duration::from_secs(60)).await;
        let seed = harness.create().await;
        let store = Arc::new(store);
        let custody = Arc::new(store.create_credential_custody_fixture().await);
        let provider = RoutedCredentialProvider::with_services(
            custody.clone(),
            seed.credential.reaches.clone(),
        )
        .await;
        let homes = Homes::with_authority(&harness, "local", store.clone());
        let adapter = cold_home_adapter(&harness, homes.clone());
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
        // The in-memory provider has no cluster router. Persist the routing
        // fixture under the real Create lease before exercising storage.
        assert_eq!(
            if journaled {
                store.begin_journaled_cold_create_allocation(&claim).await
            } else {
                store.begin_cold_create_allocation(&claim).await
            }
            .unwrap(),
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

    pub(super) fn worker(&self, claim: &OperationContext) -> Arc<SandboxWorker> {
        self.worker_with_engine(claim, false)
    }

    pub(super) fn worker_with_engine(
        &self,
        claim: &OperationContext,
        provision_engine_enabled: bool,
    ) -> Arc<SandboxWorker> {
        let mut config = SandboxWorkerConfig::new(
            &claim.lease.owner_member,
            "test",
            fixture_image(),
            self.harness.policy.clone(),
        )
        .with_home_policy(Some(home_policy()));
        config.provision_engine_enabled = provision_engine_enabled;
        SandboxWorker::new(
            self.harness.worker_dependencies(
                self.store.clone(),
                self.adapter.clone(),
                self.provider.controller.clone(),
            ),
            config,
        )
    }

    pub(super) async fn accept_managed_key(&self) {
        self.provider
            .controller
            .issue_for_create(
                &self.custody,
                &self.parent().await,
                &self.claim,
                SystemTime::now(),
            )
            .await
            .expect("the original Create must have an accepted credential before takeover");
    }

    pub(super) async fn create(
        &self,
        claim: &OperationContext,
    ) -> Result<ColdCreateReceipt, PhaseBError> {
        self.create_with_engine(claim, false).await
    }

    pub(super) async fn create_with_engine(
        &self,
        claim: &OperationContext,
        provision_engine_enabled: bool,
    ) -> Result<ColdCreateReceipt, PhaseBError> {
        self.worker_with_engine(claim, provision_engine_enabled)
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
