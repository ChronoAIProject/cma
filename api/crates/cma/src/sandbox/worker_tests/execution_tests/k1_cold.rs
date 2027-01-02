use super::*;
use crate::sandbox::credential::tests::RoutedCredentialProvider;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext, PhaseBError};
use crate::sandbox::worker::native_create::ColdCreateReceipt;
use crate::sandbox::worker_tests::harness::fenced_mongo::{Fixture, LeaseTiming};
use crate::store::{MongoProfileStore, MongoSandboxCredentialStore, MongoSandboxStore};
use layer2_core::profiles::PublicValueTestScanner;
use layer2_core::profiles::ThinkingEffort;
use layer2_core::sandbox::store::{SandboxAdmission, SandboxAdmissionName, SandboxAdmissionStore};
use mongodb::bson::doc;

pub(in crate::sandbox::worker_tests) struct ColdFixture {
    pub(in crate::sandbox::worker_tests) mongo: Fixture,
    pub(in crate::sandbox::worker_tests) harness: Harness,
    pub(in crate::sandbox::worker_tests) context: OperationContext,
    pub(in crate::sandbox::worker_tests) custody: Arc<MongoSandboxCredentialStore>,
    pub(in crate::sandbox::worker_tests) credentials: RoutedCredentialProvider,
}

impl ColdFixture {
    pub(in crate::sandbox::worker_tests) async fn open(
        install: Vec<String>,
        execution: Option<ProvisioningExecution>,
    ) -> Self {
        Self::open_with_routing(install, execution, None).await
    }

    pub(in crate::sandbox::worker_tests) async fn open_with_routing(
        install: Vec<String>,
        execution: Option<ProvisioningExecution>,
        native_deployment: Option<&str>,
    ) -> Self {
        Self::open_for_route_and_origin(install, execution, native_deployment, None).await
    }

    pub(in crate::sandbox::worker_tests) async fn open_for_route_and_origin(
        install: Vec<String>,
        execution: Option<ProvisioningExecution>,
        native_deployment: Option<&str>,
        lifecycle_operation: Option<&str>,
    ) -> Self {
        Self::open_inner(
            install,
            execution,
            native_deployment,
            lifecycle_operation,
            None,
        )
        .await
        .0
    }

    pub(in crate::sandbox::worker_tests) async fn open_signed(
        lifecycle_operation: Option<&str>,
        lifetime: u64,
    ) -> (Self, Arc<crate::auth::AuthState>) {
        let (fixture, auth) =
            Self::open_inner(vec![], None, None, lifecycle_operation, Some(lifetime)).await;
        (fixture, auth.unwrap())
    }

    pub(in crate::sandbox::worker_tests) async fn sign_in(
        auth: &crate::auth::AuthState,
        owner: &layer2_core::SubjectId,
        token: &str,
        lifetime: u64,
    ) {
        auth.store_sign_in(
            owner.clone(),
            cma_auth::DurableSubjectTokens {
                access_token: cma_auth::SecretValue::new(token.into()),
                refresh_token: Some(cma_auth::SecretValue::new("renew-sign-in".into())),
                expires_at: SystemTime::now() + Duration::from_secs(lifetime),
            },
            layer2_core::Authorization::none(),
            Default::default(),
        )
        .await
        .unwrap();
    }

    async fn open_inner(
        install: Vec<String>,
        execution: Option<ProvisioningExecution>,
        native_deployment: Option<&str>,
        lifecycle_operation: Option<&str>,
        sign_in_lifetime: Option<u64>,
    ) -> (Self, Option<Arc<crate::auth::AuthState>>) {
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
        if let Some(deployment) = native_deployment {
            let database = mongo.client.database(&name);
            crate::store::runtime_routing::MongoRuntimeRouting::open(&database, deployment, true)
                .await
                .unwrap();
        }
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
                &PublicValueTestScanner([]),
            )
            .await
            .unwrap();
        mongo
            .store
            .install_sandbox_admission_routing_fixture()
            .unwrap();
        let custody = Arc::new(mongo.store.create_credential_custody_fixture().await);
        let mut credentials = RoutedCredentialProvider::new(custody.clone()).await;
        let harness = Harness::new(install, 0, Duration::ZERO).await;
        let mut sandbox = harness.create().await;
        sandbox.work.execution = execution;
        if let Some(operation_id) = lifecycle_operation {
            sandbox.origin = SandboxOrigin::Lifecycle {
                operation_id: operation_id.into(),
            };
            sandbox.profile.content.workspace_profiles = vec![
                crate::sandbox::worker_tests::seed_empty_workspace_profile(&profiles, 0).await,
            ];
            sandbox.profile.digest =
                layer2_core::profiles::content_digest(&sandbox.profile.content).unwrap();
        }
        let auth = if let Some(seconds) = sign_in_lifetime {
            let (controller, auth) = credentials.personal(custody.clone()).await;
            Self::sign_in(&auth, &sandbox.owner, "owner-token", seconds).await;
            credentials.controller = controller;
            Some(auth)
        } else {
            None
        };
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
        let mut fixture = Self {
            mongo,
            harness,
            context,
            custody,
            credentials,
        };
        fixture.context = fixture.stage_execution_lease(&fixture.context).await;
        (fixture, auth)
    }

    pub(in crate::sandbox::worker_tests) async fn stage_execution_lease(
        &self,
        ctx: &OperationContext,
    ) -> OperationContext {
        // Keep the lease live through one effect invocation without introducing
        // a concurrent write when the test advances the provider's Tokio clock.
        // Ordinary retry still takes over after this lease expires.
        let now = self
            .mongo
            .store
            .sandbox_phases("provisioning")
            .server_time_ms()
            .await
            .unwrap();
        let lease_until_ms = now + 15_000;
        assert!(lease_until_ms < ctx.lease.deadline_at_ms);
        let lease = mongodb::bson::serialize_to_document(&ctx.lease).unwrap();
        let receipt = self
            .mongo
            .rows
            .update_one(
                doc! {
                    "_id": ctx.resource_id(),
                    "status": "provisioning",
                    "op_lease": lease,
                    "owner_epoch": i64::try_from(ctx.owner_epoch).unwrap(),
                    "$expr": { "$gt": ["$op_lease.lease_until_ms", { "$toLong": "$$NOW" }] },
                },
                doc! { "$set": { "op_lease.lease_until_ms": lease_until_ms } },
            )
            .await
            .unwrap();
        assert_eq!(receipt.modified_count, 1);
        let mut context = ctx.clone();
        context.lease.lease_until_ms = lease_until_ms;
        context
    }

    pub(in crate::sandbox::worker_tests) async fn read(&self) -> Sandbox {
        self.mongo
            .store
            .get_sandbox(&self.context.sandbox_id)
            .await
            .unwrap()
            .unwrap()
    }

    pub(in crate::sandbox::worker_tests) async fn accept_managed_key(&self) {
        self.credentials
            .controller
            .issue_for_create(
                &self.custody,
                &self.read().await,
                &self.context,
                SystemTime::now(),
            )
            .await
            .unwrap();
        assert_eq!(self.credentials.mint_requests().len(), 1);
    }

    pub(in crate::sandbox::worker_tests) async fn read_scheduled_context(
        &self,
    ) -> OperationContext {
        let row = self
            .mongo
            .rows
            .find_one(doc! {"_id": self.context.resource_id()})
            .await
            .unwrap()
            .unwrap();
        let mut context = self.context.clone();
        context.lease =
            mongodb::bson::deserialize_from_document(row.get_document("op_lease").unwrap().clone())
                .unwrap();
        context.owner_epoch = u64::try_from(row.get_i64("owner_epoch").unwrap()).unwrap();
        context.runtime_generation =
            u64::try_from(row.get_i64("runtime_generation").unwrap()).unwrap();
        // Create omits the initial attempt. A scheduled retry persists its number.
        context.attempt = match row.get("op_attempt") {
            Some(value) => mongodb::bson::deserialize_from_bson(value.clone()).unwrap(),
            None => 0,
        };
        context.quiescence_target =
            mongodb::bson::deserialize_from_bson(row.get("op_quiescence_target").unwrap().clone())
                .unwrap();
        context
    }

    pub(in crate::sandbox::worker_tests) async fn execute(
        &self,
        worker: &SandboxWorker,
    ) -> Result<ColdCreateReceipt, PhaseBError> {
        self.execute_claim(worker, &self.context).await
    }

    pub(in crate::sandbox::worker_tests) async fn execute_claim(
        &self,
        worker: &SandboxWorker,
        context: &OperationContext,
    ) -> Result<ColdCreateReceipt, PhaseBError> {
        assert_eq!(context.sandbox_id, self.context.sandbox_id);
        worker
            .execute_cold_create_in_fixture_scope(
                &self.mongo.store,
                Some(&self.credentials.controller),
                &self.custody,
                context,
            )
            .await
    }

    pub(in crate::sandbox::worker_tests) async fn execute_b2(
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
        let mut renewed_at = std::time::Instant::now();
        loop {
            tokio::select! {
                result = &mut execution => return result,
                () = tokio::time::sleep(Duration::from_secs(2)) => {
                    // Mongo's lease clock keeps real time even when a test advances Tokio time.
                    if renewed_at.elapsed() < Duration::from_secs(2) {
                        continue;
                    }
                    let now = phases.server_time_ms().await.unwrap();
                    assert!(now < lease.lease.lease_until_ms, "cold Create fixture lease expired");
                    if lease.lease.renew(now).is_none() {
                        continue;
                    }
                    match phases.renew_operation_lease(&lease, now).await.unwrap() {
                        Confirmed::Applied(renewed) | Confirmed::Replayed(renewed) => lease.lease = renewed,
                        result => panic!("cold Create fixture lost its lease: {result:?}"),
                    }
                    renewed_at = std::time::Instant::now();
                }
            }
        }
    }
}
