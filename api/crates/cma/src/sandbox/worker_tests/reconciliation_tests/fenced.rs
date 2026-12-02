use super::super::harness::fenced_mongo::{Fixture, LeaseTiming};
use super::inventory::RetainedHomes;
use super::*;
use crate::sandbox::credential::{ManagedSandboxCredentials, SandboxCredentialCustody};
use crate::sandbox::worker::fenced_timeout::Confirmed;
use crate::store::MongoSandboxStore;
use crate::store::{DefaultProfileSpec, MongoProfileStore};
use cma_am_mongo_primitives::guarded::TransitionOutcome;
use layer2_core::sandbox::binding::ProvidedCredential;
use layer2_core::sandbox::store::{SandboxAdmission, SandboxAdmissionName, SandboxAdmissionStore};
use layer2_core::sandbox::RuntimeBinding;
use layer2_core::sandbox::{SandboxCredentialSource, SandboxHome};
use layer3_adapter::HomeVolumeReceipt;

pub(super) struct MongoReconciliation {
    fixture: Fixture,
    pub(super) harness: Harness,
    pub(super) store: Arc<MongoSandboxStore>,
    homes: Arc<RetainedHomes>,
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
            homes: Arc::new(RetainedHomes::default()),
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
                &[],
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
            self.store.begin_cold_create_allocation(&ctx).await.unwrap(),
            TransitionOutcome::Applied
        );
        let mut sandbox = self
            .store
            .read_executing_create(&ctx)
            .await
            .unwrap()
            .unwrap();
        let mut home = SandboxHome::reserve(&id, home_tests::home_policy()).unwrap();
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
            storage_reference: "fixture-home".into(),
            storage_generation: "original-generation".into(),
            native_authority: None,
        })
        .unwrap();
        self.homes
            .0
            .lock()
            .unwrap()
            .push(home.attachment().unwrap());
        sandbox.lifecycle.home = Some(Box::new(home));
        let previous = sandbox.revision;
        sandbox.revision += 1;
        assert_eq!(
            self.store
                .save_cold_create_progress(&ctx, previous, &sandbox)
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
                .save_cold_create_progress(&ctx, previous, &sandbox)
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
        let status = self.harness.adapter.runtime_status(&handle).await.unwrap();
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
            boot_id: Some(status.boot_id),
            bound_at: rfc3339_at(now),
        });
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
    use layer2_core::sandbox::store::{
        SandboxEventStore, SandboxLifecycleCommandDisposition, SandboxLifecycleCommandResult,
        SandboxReconciliationStore, SandboxRuntimeLossOutcome, SandboxRuntimeLossRequest,
        SandboxTransactionStore, SandboxWorkerStore,
    };
    use layer2_core::sandbox::SandboxCheckpointRef;

    let fixture = MongoReconciliation::open().await;
    let mut active = MongoSandboxStore::retained_pause_fixture_sandbox();
    let source = active.runtime.clone().unwrap();
    let original_image = source.runtime_version.clone();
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
    active.lifecycle.checkpoints.latest = Some(checkpoint.clone());
    fixture.seed(&active).await;
    let lost_at = layer2_core::now_rfc3339();
    let loss = SandboxRuntimeLossRequest {
        sandbox_id: active.id.clone(),
        expected_revision: active.revision,
        expected_runtime: Some(source.clone()),
        native_retirement_finality: false,
        retain_runtime: true,
        interruption_cause: Default::default(),
        observed_at: lost_at.clone(),
    };
    assert_eq!(
        fixture
            .store
            .recover_runtime_loss(loss.clone())
            .await
            .unwrap(),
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
        fixture
            .store
            .recover_runtime_loss(loss.clone())
            .await
            .unwrap(),
        SandboxRuntimeLossOutcome::Superseded
    );
    assert_eq!(fixture.stored(&active.id).await, recovering);

    // Use the native retained-home admission boundary for the replacement boot.
    // Its input carries the same immutable home and checkpoint as the loss result.
    let mut paused = active.clone();
    paused.status = SandboxStatus::Paused;
    paused.runtime = None;
    paused.lifecycle.suspended_runtime = Some(Box::new(source.clone()));
    paused.lifecycle.home_recovery = recovering.lifecycle.home_recovery.clone();
    paused.updated_at = lost_at.clone();
    paused.work = SandboxWorkState::settled(lost_at.clone());
    paused.hydrate_operation_lease(None);

    let historical = MongoReconciliation::open().await;
    let mut imported = paused.clone();
    imported.lifecycle.suspended_runtime = None;
    historical.seed(&imported).await;
    assert!(historical
        .store
        .runtime_loss_image(&imported)
        .await
        .unwrap()
        .is_none());
    let request = SandboxLifecycleCommand::revive(
        imported.id.clone(),
        imported.owner.clone(),
        lost_at.clone(),
        SandboxReviveCause::RuntimeLost,
    );
    let refused = historical
        .store
        .commit_sandbox_lifecycle_command(&imported, &request)
        .await;
    assert!(matches!(
        refused,
        Ok(SandboxLifecycleCommandResult::NotEligible(_))
            | Err(SandboxStoreError::Conflict | SandboxStoreError::InvalidTransaction(_))
    ));
    let held = historical.stored(&imported.id).await;
    assert_eq!(held, imported);
    assert_eq!(
        held.lifecycle.checkpoints.latest.as_ref(),
        Some(&checkpoint)
    );
    assert_eq!(held.lifecycle.home.as_deref(), Some(home.as_ref()));
    assert!(held.lifecycle.runtime_provision.is_none());
    assert!(historical.harness.backend.requests().await.is_empty());
    assert!(historical
        .store
        .sandbox_events(&imported.id, 0, 100)
        .await
        .unwrap()
        .is_empty());
    historical.close().await;

    let mut native = MongoReconciliation::open().await;
    let newer = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    assert_ne!(newer, original_image);
    native.store = Arc::new((*native.store).clone().with_managed_runtime_version(newer));
    native.seed(&paused).await;
    let request = SandboxLifecycleCommand::revive(
        paused.id.clone(),
        paused.owner.clone(),
        layer2_core::now_rfc3339(),
        SandboxReviveCause::RuntimeLost,
    );
    let SandboxLifecycleCommandResult::Accepted(admitted) = native
        .store
        .commit_sandbox_lifecycle_command(&paused, &request)
        .await
        .unwrap()
    else {
        panic!("verified retained Home must admit Revive")
    };
    assert_eq!(
        admitted.disposition,
        SandboxLifecycleCommandDisposition::Scheduled
    );
    let ctx = native
        .store
        .read_admitted_sandbox_operation(
            &paused.id,
            layer2_core::sandbox_shard_id(paused.id.as_str()),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ctx.lease.op_kind, MajorOpKind::ReviveSandbox);
    let recovered = lifecycle_queue_tests::b3_mongo_contracts::complete_c1b_retained_revive(
        native.store.clone(),
        &ctx,
        &admitted.sandbox,
    )
    .await;
    assert_eq!(
        recovered.status,
        SandboxStatus::Active,
        "{:?}",
        recovered.failure
    );
    let replacement = recovered.runtime.as_ref().unwrap();
    assert_eq!(replacement.runtime_id, source.runtime_id);
    assert_ne!(replacement.boot_id, source.boot_id);
    assert!(replacement.provision_generation > source.provision_generation);
    assert_eq!(replacement.runtime_version, original_image);
    assert_eq!(recovered.lifecycle.home.as_deref(), Some(home.as_ref()));
    assert_eq!(
        recovered.lifecycle.checkpoints.latest.as_ref(),
        Some(&checkpoint)
    );
    assert_retired_boot_refused(&recovered, &source, &home);
    let before = native
        .store
        .sandbox_events(&recovered.id, 0, 100)
        .await
        .unwrap();
    assert_eq!(
        native
            .store
            .recover_runtime_loss(SandboxRuntimeLossRequest {
                expected_revision: recovered.revision,
                observed_at: layer2_core::now_rfc3339(),
                ..loss
            })
            .await
            .unwrap(),
        SandboxRuntimeLossOutcome::Superseded
    );
    assert_eq!(native.stored(&recovered.id).await, recovered);
    assert_eq!(
        native
            .store
            .sandbox_events(&recovered.id, 0, 100)
            .await
            .unwrap(),
        before
    );
    native.close().await;
    fixture.close().await;
}
