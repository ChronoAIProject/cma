use super::super::harness::fenced_mongo::{Fixture, LeaseTiming};
use super::inventory::{adopted_status, RetainedHomes};
use super::*;
use crate::sandbox::credential::{ManagedSandboxCredentials, SandboxCredentialCustody};
use crate::sandbox::worker::fenced_timeout::Confirmed;
use crate::store::MongoSandboxStore;
use crate::store::{DefaultProfileSpec, MongoProfileStore};
use cma_core_store::guarded::TransitionOutcome;
use layer2_core::profiles::PublicValueTestScanner;
use layer2_core::sandbox::binding::ProvidedCredential;
use layer2_core::sandbox::store::{SandboxAdmission, SandboxAdmissionName, SandboxAdmissionStore};
use layer2_core::sandbox::RuntimeBinding;
use layer2_core::sandbox::SandboxCredentialSource;

pub(super) struct MongoReconciliation {
    fixture: Fixture,
    pub(super) harness: Harness,
    pub(super) store: Arc<MongoSandboxStore>,
    pub(super) homes: Arc<RetainedHomes>,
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
        let mut harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
        let homes = Arc::new(RetainedHomes::default());
        let mut spec = CodexSandboxSpec::default();
        spec.deployment.image.uri = pinned_runtime_image();
        harness.adapter = Arc::new(
            CodexAdapter::with_backend(harness.backend.clone(), spec)
                .with_home_volumes(homes.clone()),
        );
        Self {
            fixture,
            harness,
            store,
            homes,
        }
    }

    pub(super) fn adapter(&self, image: &str) -> Arc<dyn SandboxAdapter> {
        let mut spec = CodexSandboxSpec::default();
        spec.deployment.image.uri = image.into();
        Arc::new(
            CodexAdapter::with_backend(self.harness.backend.clone(), spec)
                .with_home_volumes(self.homes.clone()),
        )
    }

    fn worker(&self, adapter: Arc<dyn SandboxAdapter>, image: &str) -> Arc<SandboxWorker> {
        let dependencies = self.harness.worker_dependencies(
            self.store.clone(),
            adapter,
            self.harness.credentials.clone(),
        );
        SandboxWorker::new(
            dependencies,
            SandboxWorkerConfig::new("fixture-worker", "test", image, self.harness.policy.clone()),
        )
    }

    pub(super) async fn prepare_create(
        &self,
        image: &str,
        adapter: Arc<dyn SandboxAdapter>,
    ) -> PendingCreate {
        let profiles =
            MongoProfileStore::open(&self.fixture.client, &self.fixture.rows.namespace().db)
                .await
                .unwrap();
        profiles
            .seed_default_profiles(
                &DefaultProfileSpec {
                    cpu_millis: 1_000,
                    memory_mib: 1_024,
                    agent_model: "fixture-model".into(),
                    agent_effort: layer2_core::profiles::ThinkingEffort::High,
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
        let mut sandbox = self.harness.create().await;
        let key = ProvidedCredential::new("nyx_fixture_supplied_0000000000000001".into()).unwrap();
        sandbox.credential.source = SandboxCredentialSource::Provided {
            key_sha256: key.sha256(),
        };
        sandbox.work.execution = Some(Default::default());
        let custody = self.store.create_credential_custody_fixture().await;
        custody
            .insert(
                ManagedSandboxCredentials::provided_material(
                    &sandbox.id,
                    &sandbox.owner,
                    &[],
                    &key,
                )
                .unwrap(),
            )
            .await
            .unwrap();
        let id = sandbox.id.clone();
        let name = sandbox.name.clone();
        self.store
            .admit_sandbox(
                SandboxAdmission::new(
                    sandbox,
                    SandboxAdmissionName::Allocate(name),
                    10,
                    layer2_core::now_rfc3339(),
                )
                .unwrap(),
            )
            .await
            .unwrap();
        let ctx = self
            .store
            .read_admitted_sandbox_operation(&id, layer2_core::sandbox_shard_id(id.as_str()))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(ctx.lease.op_kind, MajorOpKind::ProvisionSandbox);
        assert_eq!(
            self.store
                .core()
                .begin_cold_create_allocation(&ctx)
                .await
                .unwrap(),
            TransitionOutcome::Applied
        );
        let mut sandbox = self
            .store
            .read_executing_create(&ctx)
            .await
            .unwrap()
            .unwrap();
        sandbox.lifecycle.home = Some(Box::new(self.homes.retained_home(&id)));
        let previous = sandbox.revision;
        sandbox.revision += 1;
        assert_eq!(
            self.store
                .core()
                .save_cold_create_progress(
                    &ctx,
                    previous,
                    &sandbox,
                    crate::store::sandbox_replacement_fields
                )
                .await
                .unwrap(),
            TransitionOutcome::Applied
        );
        let worker = self.worker(adapter.clone(), image);
        let request = worker.cold_provision_request(&ctx, &sandbox).await.unwrap();
        let handle = adapter.provision_runtime(&request).await.unwrap();
        let status = adapter.runtime_status(&handle).await.unwrap();
        assert_eq!(status.generation, ctx.runtime_generation);
        sandbox.runtime = Some(RuntimeBinding {
            boot_id: Some(status.boot_id),
            runtime_id: handle.0,
            runtime_version: request.spec.runtime_image.unwrap(),
            provision_generation: Some(ctx.runtime_generation),
            bound_at: layer2_core::now_rfc3339(),
        });
        sandbox.lifecycle.runtime_generation_high_water = ctx.runtime_generation;
        let previous = sandbox.revision;
        sandbox.revision += 1;
        sandbox.updated_at = layer2_core::now_rfc3339();
        assert_eq!(
            self.store
                .core()
                .save_cold_create_progress(
                    &ctx,
                    previous,
                    &sandbox,
                    crate::store::sandbox_replacement_fields
                )
                .await
                .unwrap(),
            TransitionOutcome::Applied
        );
        assert_eq!(self.stored(&id).await, sandbox);
        PendingCreate {
            ctx,
            sandbox,
            custody,
        }
    }

    pub(super) async fn finish_create(
        &self,
        pending: PendingCreate,
        image: &str,
        adapter: Arc<dyn SandboxAdapter>,
    ) -> Sandbox {
        let worker = self.worker(adapter, image);
        let receipt = worker
            .execute_cold_create_in_fixture_scope(&self.store, None, &pending.custody, &pending.ctx)
            .await
            .unwrap();
        assert_eq!(
            self.store
                .commit_cold_create(
                    &pending.ctx,
                    &pending.custody,
                    receipt,
                    &layer2_core::now_rfc3339()
                )
                .await
                .unwrap(),
            Confirmed::Applied(())
        );
        self.stored(&pending.ctx.sandbox_id).await
    }

    pub(super) async fn active(&self) -> (Sandbox, SystemTime) {
        let (sandbox, now) = self.active_snapshot().await;
        self.seed(&sandbox).await;
        (sandbox, now)
    }

    pub(super) async fn active_snapshot(&self) -> (Sandbox, SystemTime) {
        self.bootstrap_snapshot(self.harness.create().await).await
    }

    pub(super) async fn bootstrap_snapshot(&self, mut sandbox: Sandbox) -> (Sandbox, SystemTime) {
        sandbox.lifecycle.home = Some(Box::new(self.homes.retained_home(&sandbox.id)));
        let now = SystemTime::now();
        let material = self
            .harness
            .credentials
            .issue(&sandbox, 1, now)
            .await
            .unwrap();
        sandbox.credential.key_generation = 1;
        sandbox.credential.current = Some(material.authority.clone());
        let mut binding = SandboxWorker::bootstrap_fixture_runtime(
            self.harness.adapter.as_ref(),
            &mut sandbox,
            material,
            layer2_core::sandbox::ProvisioningExecution::default(),
            rfc3339_at(now),
        )
        .await;
        let handle = RuntimeHandle::new(binding.runtime_id.clone());
        binding.runtime_version = self
            .harness
            .backend
            .snapshot(&handle)
            .await
            .unwrap()
            .request
            .image
            .uri;
        let status = self.harness.adapter.runtime_status(&handle).await.unwrap();
        assert!(status.installation_ready && status.credential_ready);
        sandbox.status = SandboxStatus::Active;
        sandbox.credential.delivered = true;
        sandbox.runtime = Some(binding);
        sandbox.lifecycle.runtime_generation_high_water = 1;
        sandbox.hydrate_operation_lease(None);
        sandbox.work = SandboxWorkState::settled(rfc3339_at(now));
        sandbox.updated_at = rfc3339_at(now);
        sandbox.last_activity_at = rfc3339_at(now);
        sandbox.revision = 1;
        (sandbox, now)
    }

    pub(super) async fn seed(&self, sandbox: &Sandbox) {
        self.store.create_sandbox(sandbox.clone()).await.unwrap();
        let placed = self.fixture.rows.update_one(
            mongodb::bson::doc! {"_id": sandbox.id.as_str()},
            mongodb::bson::doc! {"$set": {"shard_id": i32::from(layer2_core::sandbox_shard_id(sandbox.id.as_str()))}},
        ).await.unwrap();
        assert_eq!(placed.matched_count, 1);
        assert_eq!(self.stored(&sandbox.id).await, *sandbox);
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

pub(super) async fn runtime_loss_restores_verified_home_and_holds_historical_unknowns() {
    use crate::sandbox::worker::fenced_timeout::PhaseBError;
    use crate::sandbox::worker_tests::native_suspension_tests::{
        runtime_image, FencedNativeFixture,
    };
    use layer2_core::sandbox::store::{
        SandboxEventStore, SandboxReconciliationStore, SandboxRuntimeLossOutcome,
        SandboxRuntimeLossRequest, SandboxWorkerStore,
    };
    use layer2_core::sandbox::SandboxCheckpointRef;
    use mongodb::bson::{self, doc};

    let original_default = runtime_image();
    let newer = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    for historical in [false, true] {
        let fixture = FencedNativeFixture::new().await;
        let created = fixture.create().await;
        let mut active = fixture
            .drive(&created.id, SandboxStatus::Active, &original_default)
            .await;
        let source = active.runtime.clone().unwrap();
        let original_image = source.runtime_version.clone();
        assert_ne!(newer, original_image);
        let home = active.lifecycle.home.clone().unwrap();
        assert!(home.attachment().is_some());
        let checkpoint = SandboxCheckpointRef::seal(
            &layer3_adapter::CheckpointReceipt {
                epoch: 1,
                object_reference: "checkpoint/retained-image".into(),
                sha256: "a".repeat(64),
                writers: layer3_adapter::WriterState::Resumed,
            },
            &[],
            active.updated_at.clone(),
        )
        .unwrap();
        // Import the historical checkpoint into the actual numbered Create row.
        // No runtime, operation, fence or event evidence is replaced.
        let store = &fixture.store;
        let id = &active.id;
        let (_, rows, _) = store.reconciliation_collections();
        let imported = rows.update_one(
            doc! {"_id": active.id.as_str(), "revision": i64::try_from(active.revision).unwrap()},
            doc! {"$set": {"record.lifecycle.checkpoints.latest": bson::serialize_to_bson(&checkpoint).unwrap()}},
        ).await.unwrap();
        assert_eq!(imported.matched_count, 1);
        active.lifecycle.checkpoints.latest = Some(checkpoint.clone());
        assert_eq!(fixture.stored(&active.id).await, active);
        let adapter = fixture.adapter(&original_default);
        let handle = RuntimeHandle::new(source.runtime_id.clone());
        let old_boot = adopted_status(adapter.as_ref(), &active).await;
        assert_eq!(source.boot_id.as_ref(), Some(&old_boot.boot_id));
        let original_request = fixture.backend().request().await;
        assert_eq!(original_request.image.uri, original_image);
        fixture.backend().lose_process().await;
        assert!(adapter.runtime_status(&handle).await.is_err());
        let loss = SandboxRuntimeLossRequest {
            sandbox_id: active.id.clone(),
            expected_revision: active.revision,
            expected_lease: active.operation_lease().cloned(),
            expected_runtime: Some(source.clone()),
            native_retirement_finality: false,
            retain_runtime: true,
            interruption_cause: Default::default(),
            observed_at: layer2_core::now_rfc3339(),
        };
        assert_eq!(
            store.recover_runtime_loss(loss.clone()).await.unwrap(),
            SandboxRuntimeLossOutcome::RecoveryScheduled
        );
        let recovering = fixture.stored(&active.id).await;
        assert_eq!(recovering.status, SandboxStatus::Reviving);
        assert!(recovering.runtime.is_none());
        assert_eq!(recovering.retained_runtime_binding(), Some(&source));
        assert_eq!(recovering.lifecycle.home.as_deref(), Some(home.as_ref()));
        assert_eq!(
            recovering.lifecycle.checkpoints.latest.as_ref(),
            Some(&checkpoint)
        );
        assert!(recovering.retained_home_recovery().is_some());
        assert_eq!(
            store.recover_runtime_loss(loss.clone()).await.unwrap(),
            SandboxRuntimeLossOutcome::Superseded
        );
        assert_eq!(fixture.stored(&active.id).await, recovering);
        let ctx = store
            .read_admitted_sandbox_operation(id, layer2_core::sandbox_shard_id(id.as_str()))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(ctx.lease.op_kind, MajorOpKind::ReviveSandbox);
        assert_eq!(recovering.in_flight_operation(), Some(&ctx.lease));
        let inputs = store
            .read_retained_revive_inputs(&ctx)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(inputs.sandbox, recovering);
        let before_events = store.sandbox_events(id, 0, 100).await.unwrap();
        let before_calls = fixture.backend().calls.snapshot();
        if historical {
            let removed = rows.update_one(
                doc! {"_id": active.id.as_str(), "op_lease.op_id": &ctx.lease.op_id,
                    "op_lease.op_fence": i64::try_from(ctx.lease.op_fence).unwrap()},
                doc! {"$unset": {"record.lifecycle.suspended_runtime": "", "runtime_image": "", "runtime_loss_image": ""}},
            ).await.unwrap();
            assert_eq!(removed.matched_count, 1);
            let mut imported = recovering.clone();
            imported.lifecycle.suspended_runtime = None;
            assert!(store.runtime_loss_image(&imported).await.unwrap().is_none());
            let key = doc! {"_id": id.as_str()};
            let row = rows.find_one(key.clone()).await.unwrap().unwrap();
            let custody = Arc::new(store.create_credential_custody_fixture().await);
            let worker = fixture.worker(&newer);
            let refused = worker
                .execute_retained_revive(store, &ctx, None, &custody)
                .await;
            assert!(matches!(
                refused,
                Err(PhaseBError::RetainedRuntimeUnverified)
            ));
            assert_eq!(rows.find_one(key).await.unwrap(), Some(row));
            assert_eq!(fixture.backend().calls.snapshot(), before_calls);
            assert_eq!(fixture.backend().request().await, original_request);
            assert!(adapter.runtime_status(&handle).await.is_err());
            let events = store.sandbox_events(id, 0, 100).await.unwrap();
            assert_eq!(events, before_events);
            let held = fixture.stored(&active.id).await;
            assert_eq!(held, imported);
            assert_eq!(
                held.lifecycle.checkpoints.latest.as_ref(),
                Some(&checkpoint)
            );
            assert_eq!(held.lifecycle.home.as_deref(), Some(home.as_ref()));
            assert!(held.lifecycle.runtime_provision.is_none());
        } else {
            // Wait for the worker's real claim on the loss-issued lease.
            let due = SystemTime::UNIX_EPOCH
                + Duration::from_millis(u64::try_from(ctx.lease.lease_until_ms).unwrap());
            if let Ok(delay) = due.duration_since(SystemTime::now()) {
                tokio::time::sleep(delay + Duration::from_millis(10)).await;
            }
            let recovered = fixture
                .drive(&active.id, SandboxStatus::Active, &newer)
                .await;
            assert_eq!(
                recovered.status,
                SandboxStatus::Active,
                "{:?}",
                recovered.failure
            );
            assert_eq!(recovered.operation_lease().unwrap().op_id, ctx.lease.op_id);
            let replacement = recovered.runtime.as_ref().unwrap();
            assert_eq!(replacement.runtime_id, source.runtime_id);
            assert_ne!(replacement.boot_id, source.boot_id);
            assert!(replacement.provision_generation > source.provision_generation);
            assert_eq!(replacement.runtime_version, original_image);
            let request = fixture.backend().request().await;
            assert_eq!(request.image, original_request.image);
            assert_eq!(request.volumes, original_request.volumes);
            let effects = fixture.backend().calls.snapshot();
            let resume_count = |calls: &[String]| {
                calls
                    .iter()
                    .filter(|effect| effect.as_str() == "resume")
                    .count()
            };
            assert_eq!(resume_count(&effects), resume_count(&before_calls) + 1);
            let adapter = fixture.adapter(&newer);
            let boot = adopted_status(adapter.as_ref(), &recovered).await;
            assert_eq!(replacement.boot_id.as_ref(), Some(&boot.boot_id));
            assert_eq!(replacement.provision_generation, Some(boot.generation));
            assert_eq!(recovered.lifecycle.home.as_deref(), Some(home.as_ref()));
            assert_eq!(
                recovered.lifecycle.checkpoints.latest.as_ref(),
                Some(&checkpoint)
            );
            assert_retired_boot_refused(&recovered, &source, &home);
            assert!(!matches!(
                recovered.runtime_process_matches(&old_boot),
                Ok(true)
            ));
            let before = store.sandbox_events(&recovered.id, 0, 100).await.unwrap();
            assert_eq!(
                store
                    .recover_runtime_loss(SandboxRuntimeLossRequest {
                        expected_revision: recovered.revision,
                        expected_lease: recovered.operation_lease().cloned(),
                        observed_at: layer2_core::now_rfc3339(),
                        ..loss
                    })
                    .await
                    .unwrap(),
                SandboxRuntimeLossOutcome::Superseded
            );
            assert_eq!(fixture.stored(&recovered.id).await, recovered);
            let events = store.sandbox_events(id, 0, 100).await.unwrap();
            assert_eq!(events, before);
            assert_eq!(fixture.backend().calls.snapshot(), effects);
        }
        fixture.finish().await;
    }
}
