use super::*;
use crate::sandbox::credential::tests::RoutedCredentialProvider;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext, PhaseBError};
use crate::sandbox::worker::native_create::ColdCreateReceipt;
use crate::sandbox::worker_tests::harness::fenced_mongo::{Fixture, LeaseTiming};
use crate::store::{MongoProfileStore, MongoSandboxCredentialStore, MongoSandboxStore};
use layer2_core::profiles::ThinkingEffort;
use layer2_core::sandbox::store::{SandboxAdmission, SandboxAdmissionName, SandboxAdmissionStore};
use mongodb::bson::doc;

pub(in crate::sandbox::worker_tests) struct ColdFixture {
    pub(in crate::sandbox::worker_tests) mongo: Fixture,
    pub(in crate::sandbox::worker_tests) harness: Harness,
    pub(in crate::sandbox::worker_tests) context: OperationContext,
    pub(in crate::sandbox::worker_tests) custody: Arc<MongoSandboxCredentialStore>,
    credentials: RoutedCredentialProvider,
}

impl ColdFixture {
    pub(in crate::sandbox::worker_tests) async fn open(
        install: Vec<String>,
        execution: Option<ProvisioningExecution>,
    ) -> Self {
        let mongo = Fixture::open("CHRONO_TEST_MONGODB_URI", LeaseTiming::ActiveBudget).await;
        let name = mongo.rows.namespace().db;
        // This scenario exercises a real Create admission in the fixture database.
        assert_eq!(
            mongo
                .rows
                .delete_one(doc! {"_id": mongo.ctx.resource_id()})
                .await
                .unwrap()
                .deleted_count,
            1
        );
        let profiles = MongoProfileStore::open(&mongo.client, &name).await.unwrap();
        profiles
            .seed_default_profiles(
                &crate::store::DefaultProfileSpec {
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
        mongo
            .store
            .install_sandbox_admission_routing_fixture()
            .unwrap();
        let custody = Arc::new(mongo.store.create_credential_custody_fixture().await);
        let credentials = RoutedCredentialProvider::new(custody.clone()).await;
        let harness = Harness::new(install, 0, Duration::ZERO).await;
        let mut sandbox = harness.create().await;
        sandbox.work.execution = execution;
        let id = sandbox.id.clone();
        let name = SandboxAdmissionName::Allocate(sandbox.name.clone());
        mongo
            .store
            .admit_sandbox(
                SandboxAdmission::new(sandbox, name, 1, layer2_core::now_rfc3339()).unwrap(),
            )
            .await
            .unwrap();
        let context = mongo
            .store
            .read_admitted_sandbox_operation(&id, layer2_core::sandbox_shard_id(id.as_str()))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(context.lease.op_kind, MajorOpKind::ProvisionSandbox);
        Self {
            mongo,
            harness,
            context,
            custody,
            credentials,
        }
    }

    pub(in crate::sandbox::worker_tests) async fn read(&self) -> Sandbox {
        self.mongo
            .store
            .get_sandbox(&self.context.sandbox_id)
            .await
            .unwrap()
            .unwrap()
    }

    pub(in crate::sandbox::worker_tests) async fn execute(
        &self,
        worker: &SandboxWorker,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
    ) -> Result<ColdCreateReceipt, PhaseBError> {
        let mut lease = ctx.clone();
        let mut execution = std::pin::pin!(worker.execute_cold_create_in_fixture_scope(
            store,
            Some(&self.credentials.controller),
            &self.custody,
            ctx,
        ));
        let phases = store.sandbox_phases("provisioning");
        loop {
            tokio::select! {
                result = &mut execution => return result,
                () = tokio::time::sleep(Duration::from_secs(2)) => {
                    let now = phases.server_time_ms().await.unwrap();
                    match phases.renew_operation_lease(&lease, now).await.unwrap() {
                        Confirmed::Applied(renewed) | Confirmed::Replayed(renewed) => lease.lease = renewed,
                        result => panic!("cold Create fixture lost its lease: {result:?}"),
                    }
                }
            }
        }
    }
}
