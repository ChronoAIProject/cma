use super::*;

use layer2_core::sandbox::store::{AgentLogStore, AgentStore};
use layer2_core::sandbox::AgentLogKind;

use crate::sandbox::reconciliation::SandboxReconciler;
use crate::sandbox::runtime_mapping::sandbox_spec;

fn reconciler(harness: &Harness, adapter: Arc<dyn SandboxAdapter>) -> SandboxReconciler {
    SandboxReconciler::new(
        harness.store.clone(),
        adapter,
        Arc::new(harness.policy.clone()),
        "test".into(),
    )
}

fn fresh_adapter(harness: &Harness, image: Option<&str>) -> Arc<dyn SandboxAdapter> {
    let mut spec = CodexSandboxSpec::default();
    if let Some(image) = image {
        spec.deployment.image.uri = image.into();
    }
    Arc::new(CodexAdapter::with_backend(harness.backend.clone(), spec))
}

pub(super) async fn active_with_exact_image(harness: &Harness) -> (Sandbox, SystemTime) {
    let created = harness.create().await;
    let now = start_time(&created);
    let mut active = harness.drive_active(&created.id, now).await;
    let revision = active.revision;
    active.runtime.as_mut().unwrap().runtime_version =
        CodexSandboxSpec::default().deployment.image.uri;
    active.revision += 1;
    harness
        .store
        .save_sandbox(revision, active.clone())
        .await
        .unwrap();
    (active, now)
}

#[tokio::test]
async fn runtime_loss_restores_verified_home_and_holds_historical_unknowns() {
    use layer2_core::sandbox::store::{
        SandboxEventStore, SandboxReconciliationStore, SandboxRuntimeLossOutcome,
        SandboxRuntimeLossRequest,
    };

    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let original = format!("registry.example/runtime@sha256:{}", "a".repeat(64));
    let newer = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let created = harness.create().await;
    let now = start_time(&created);
    let homes = home_tests::Homes::new(&harness);
    let retained_adapter = |image: &str| {
        let mut spec = CodexSandboxSpec::default();
        spec.deployment.image.uri = image.into();
        Arc::new(
            CodexAdapter::with_backend(harness.backend.clone(), spec)
                .with_home_volumes(homes.clone()),
        )
    };
    let adapter = retained_adapter(&original);
    let initial =
        home_tests::worker_with_image(&harness, adapter.clone(), "initial", original.clone());
    let mut active = loop {
        let current = harness.stored(&created.id).await;
        if current.status == SandboxStatus::Active {
            break current;
        }
        assert!(initial.run_one(&created.id, now).await.unwrap());
    };
    let lost = RuntimeHandle(active.runtime.as_ref().unwrap().runtime_id.clone());
    let home = active.lifecycle.home.clone().unwrap();
    assert!(home.attachment().is_some());
    // The legacy row already has immutable export metadata at cutover.
    let receipt = layer3_adapter::CheckpointReceipt {
        epoch: 1,
        object_reference: "checkpoint/retained-image".into(),
        sha256: "a".repeat(64),
        writers: layer3_adapter::WriterState::Resumed,
    };
    let checkpoint =
        layer2_core::sandbox::SandboxCheckpointRef::seal(&receipt, &[], rfc3339_at(now)).unwrap();
    let revision = active.revision;
    active.lifecycle.checkpoints.latest = Some(checkpoint.clone());
    active.revision += 1;
    harness
        .store
        .save_sandbox(revision, active.clone())
        .await
        .unwrap();
    adapter.teardown(&lost).await.unwrap();
    let loss_at = now + Duration::from_secs(1);
    assert_eq!(
        harness
            .store
            .recover_runtime_loss(SandboxRuntimeLossRequest {
                sandbox_id: active.id.clone(),
                expected_revision: active.revision,
                expected_runtime: active.runtime.clone(),
                native_retirement_finality: false,
                retain_runtime: false,
                interruption_cause: Default::default(),
                observed_at: rfc3339_at(loss_at),
            })
            .await
            .unwrap(),
        SandboxRuntimeLossOutcome::RecoveryScheduled,
    );
    let recovering = harness.stored(&active.id).await;
    assert_eq!(
        layer2_core::sandbox::store::SandboxWorkerStore::runtime_loss_image(
            harness.store.as_ref(),
            &recovering,
        )
        .await
        .unwrap()
        .as_deref(),
        Some(original.as_str())
    );
    assert!(recovering.runtime.is_none());
    assert!(recovering.lifecycle.suspended_runtime.is_none());
    assert_eq!(recovering.lifecycle.home.as_deref(), Some(home.as_ref()));
    assert!(recovering.retained_home_recovery().is_some());

    // Loading the same row without the loss receipt models an old writer.
    let historical = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let mut imported = recovering.clone();
    imported.revision = 1;
    historical
        .store
        .create_sandbox(imported.clone())
        .await
        .unwrap();
    while imported.revision < recovering.revision {
        let previous = imported.revision;
        imported.revision += 1;
        historical
            .store
            .save_sandbox(previous, imported.clone())
            .await
            .unwrap();
    }
    for event in harness
        .store
        .sandbox_events(&active.id, 0, 100)
        .await
        .unwrap()
    {
        historical
            .store
            .append_sandbox_event(&active.id, event.appended_at, event.kind)
            .await
            .unwrap();
    }
    assert_eq!(historical.stored(&active.id).await, recovering);
    let worker = historical.worker_with_runtime_image(
        "historical",
        fresh_adapter(&historical, Some(&newer)),
        &newer,
    );
    worker.run_one(&active.id, loss_at).await.unwrap();
    let held = historical.stored(&active.id).await;
    assert_eq!(held.status, SandboxStatus::Failed);
    assert!(held
        .failure
        .as_ref()
        .unwrap()
        .detail
        .contains("original runtime image could not be verified"));
    assert_eq!(
        held.lifecycle.checkpoints.latest.as_ref(),
        Some(&checkpoint)
    );
    assert_eq!(held.lifecycle.home.as_deref(), Some(home.as_ref()));
    assert!(held.lifecycle.runtime_provision.is_none());
    assert!(historical.backend.requests().await.is_empty());

    let worker =
        home_tests::worker_with_image(&harness, retained_adapter(&newer), "recovery", newer);
    for _ in 0..12 {
        worker.run_one(&active.id, loss_at).await.unwrap();
        if harness.stored(&active.id).await.status == SandboxStatus::Active {
            break;
        }
    }
    let recovered = harness.stored(&active.id).await;
    assert_eq!(
        recovered.status,
        SandboxStatus::Active,
        "{:?}",
        recovered.failure
    );
    let replacement = recovered.runtime.unwrap();
    assert_ne!(replacement.runtime_id, lost.0);
    assert_eq!(replacement.runtime_version, original);
    let runtime = harness
        .backend
        .snapshot(&RuntimeHandle(replacement.runtime_id))
        .await
        .unwrap();
    assert_eq!(runtime.request.image.uri, original);
    assert_eq!(recovered.lifecycle.home, Some(home));
    assert_eq!(recovered.lifecycle.checkpoints.latest, Some(checkpoint));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn startup_and_reconciliation_retain_the_persisted_image_across_upgrade_and_rollback() {
    let fixture = inventory::MongoReconciliation::open().await;
    let harness = &fixture.harness;
    let (active, now) = fixture.active().await;
    let adapter = fresh_adapter(harness, Some("registry.example/runtime:new"));
    let runtime = RuntimeHandle(active.runtime.as_ref().unwrap().runtime_id.clone());
    assert!(adapter.resources(&runtime).await.is_err());
    let reconciler = fixture.reconciler(adapter.clone());
    reconciler.initialize(now).await.unwrap();
    assert_eq!(fixture.stored(&active.id).await, active);
    adapter.resources(&runtime).await.unwrap();

    let before_requests = harness.backend.requests().await;
    for tick in 0..4 {
        reconciler
            .run_due(now + Duration::from_secs(tick * 15))
            .await
            .unwrap();
        assert_eq!(fixture.stored(&active.id).await, active);
        assert_eq!(adapter.runtime_inventory().await.unwrap().len(), 1);
    }
    assert_eq!(harness.backend.requests().await, before_requests);

    let rollback = fresh_adapter(harness, Some("registry.example/runtime:rollback"));
    fixture
        .reconciler(rollback.clone())
        .run_due(now + Duration::from_secs(60))
        .await
        .unwrap();
    assert_eq!(fixture.stored(&active.id).await, active);
    assert_eq!(harness.backend.requests().await, before_requests);
    rollback.resources(&runtime).await.unwrap();
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn new_allocations_use_the_new_image_while_both_cohorts_survive_rollback() {
    let fixture = inventory::MongoReconciliation::open().await;
    let harness = &fixture.harness;
    let (retained, now) = fixture.active().await;
    let old_runtime = RuntimeHandle(retained.runtime.as_ref().unwrap().runtime_id.clone());
    let old_snapshot = harness.backend.snapshot(&old_runtime).await.unwrap();
    let new_image = "registry.example/runtime:new";
    let upgraded = fixture.adapter(new_image);
    fixture
        .reconciler(upgraded.clone())
        .initialize(now)
        .await
        .unwrap();

    let pending = fixture.prepare_create(new_image, upgraded.clone()).await;
    let id = pending.sandbox.id.clone();
    let allocated = fixture
        .finish_create(pending, new_image, upgraded.clone())
        .await;
    assert_eq!(allocated.status, SandboxStatus::Active);
    assert_eq!(
        allocated.runtime.as_ref().unwrap().runtime_version,
        new_image
    );
    let new_runtime = RuntimeHandle(allocated.runtime.as_ref().unwrap().runtime_id.clone());
    assert_ne!(new_runtime, old_runtime);
    let new_snapshot = harness.backend.snapshot(&new_runtime).await.unwrap();
    assert_eq!(new_snapshot.request.image.uri, new_image);
    assert_ne!(old_snapshot.request.image.uri, new_image);

    for adapter in [upgraded, fixture.adapter(&runtime_image())] {
        let before_requests = harness.backend.requests().await;
        fixture
            .reconciler(adapter.clone())
            .run_due(now + Duration::from_secs(15))
            .await
            .unwrap();
        assert_eq!(fixture.stored(&retained.id).await, retained);
        assert_eq!(fixture.stored(&id).await, allocated);
        assert_eq!(
            harness.backend.snapshot(&old_runtime).await.unwrap(),
            old_snapshot
        );
        assert_eq!(
            harness.backend.snapshot(&new_runtime).await.unwrap(),
            new_snapshot
        );
        assert_eq!(harness.backend.requests().await, before_requests);
        assert_eq!(adapter.runtime_inventory().await.unwrap().len(), 2);
    }
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn startup_during_install_continues_on_the_adopted_old_image() {
    let fixture = inventory::MongoReconciliation::open().await;
    let harness = &fixture.harness;
    harness.backend.record_credential_requests();
    let old_image = runtime_image();
    let pending = fixture
        .prepare_create(&old_image, fixture.adapter(&old_image))
        .await;
    let installing = pending.sandbox.clone();
    let now = SystemTime::now();
    assert_eq!(installing.status, SandboxStatus::Provisioning);
    assert_eq!(
        installing.in_flight_operation().unwrap().op_kind,
        layer2_core::sandbox::lifecycle::MajorOpKind::ProvisionSandbox
    );
    assert!(!installing.credential.delivered);
    assert!(harness.backend.bootstrap_requests().is_empty());
    let adapter = fixture.adapter("registry.example/runtime:new");
    fixture
        .reconciler(adapter.clone())
        .initialize(now)
        .await
        .unwrap();
    let active = fixture
        .finish_create(pending, "registry.example/runtime:new", adapter.clone())
        .await;
    assert_eq!(active.status, SandboxStatus::Active);
    assert_eq!(active.runtime, installing.runtime);
    assert_eq!(adapter.runtime_inventory().await.unwrap().len(), 1);
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn startup_missing_runtime_without_checkpoint_fails_atomically() {
    let fixture = inventory::MongoReconciliation::open().await;
    let harness = &fixture.harness;
    let (active, _initial_now) = fixture.active().await;
    let runtime = RuntimeHandle(active.runtime.as_ref().unwrap().runtime_id.clone());
    harness.adapter.teardown(&runtime).await.unwrap();
    let durable = stamp_time(&active.updated_at);
    if let Ok(delay) = durable
        .duration_since(SystemTime::now())
        .map(|delay| delay + Duration::from_millis(10))
    {
        tokio::time::sleep(delay).await;
    }
    let now = SystemTime::now();
    let reconciler = fixture.reconciler(fresh_adapter(harness, None));
    reconciler.initialize(now).await.unwrap();
    let failed = fixture.stored(&active.id).await;
    assert_eq!(failed.status, SandboxStatus::Failed);
    assert_eq!(failed.failure.as_ref().unwrap().class, "runtime_lost");
    assert!(failed.runtime.is_none());
    reconciler.initialize(now).await.unwrap();
    assert_eq!(fixture.stored(&active.id).await, failed);
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn continuous_reconciliation_uses_live_inactivity_policy() {
    let fixture = inventory::MongoReconciliation::open().await;
    let harness = &fixture.harness;
    let (active, now) = fixture.active().await;
    let agent = lifecycle_queue_tests::ready_agent(&active, now);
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
    let policy = Arc::new(MutablePolicy(Mutex::new(harness.policy.clone())));
    let reconciler = SandboxReconciler::new(
        fixture.store.clone(),
        fresh_adapter(harness, None),
        policy.clone(),
        "test".into(),
    );
    reconciler
        .run_due(now + Duration::from_secs(800))
        .await
        .unwrap();
    assert_eq!(
        fixture.stored(&active.id).await.status,
        SandboxStatus::Active
    );
    policy.0.lock().unwrap().inactivity_pause_after_seconds = 600;
    reconciler
        .run_due(now + Duration::from_secs(800))
        .await
        .unwrap();
    let pausing = fixture.stored(&active.id).await;
    assert_eq!(pausing.status, SandboxStatus::Pausing);
    assert!(pausing
        .lifecycle
        .paused_notice
        .unwrap()
        .contains("10 minutes"));
    fixture.close().await;
}

#[tokio::test]
async fn startup_reclaims_only_provider_rows_without_a_durable_sandbox() {
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let created = harness.create().await;
    let protected = harness
        .adapter
        .provision(&sandbox_spec(&created, "test").unwrap())
        .await
        .unwrap();
    let mut orphan_spec = sandbox_spec(&created, "test").unwrap();
    orphan_spec.sandbox_id = "sbx_orphan".into();
    let orphan = harness.adapter.provision(&orphan_spec).await.unwrap();
    reconciler(&harness, fresh_adapter(&harness, None))
        .initialize(start_time(&created))
        .await
        .unwrap();
    assert!(harness.backend.snapshot(&protected).await.is_ok());
    assert!(harness.backend.snapshot(&orphan).await.is_err());
    assert_eq!(harness.stored(&created.id).await, created);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn obsolete_provider_generation_is_reclaimed_below_durable_high_water() {
    let fixture = inventory::MongoReconciliation::open().await;
    let harness = &fixture.harness;
    let (mut active, now) = fixture.active_snapshot().await;
    let old = RuntimeHandle(active.runtime.as_ref().unwrap().runtime_id.clone());
    let replacement = harness
        .adapter
        .provision_runtime(&layer3_adapter::RuntimeProvisionRequest::new(
            2,
            sandbox_spec(&active, "test").unwrap(),
        ))
        .await
        .unwrap();
    active.runtime.as_mut().unwrap().runtime_id = replacement.0.clone();
    active.runtime.as_mut().unwrap().provision_generation = Some(2);
    active.runtime.as_mut().unwrap().boot_id = Some(
        harness
            .adapter
            .runtime_status(&replacement)
            .await
            .unwrap()
            .boot_id,
    );
    active.lifecycle.runtime_generation_high_water = 2;
    fixture.seed(&active).await;
    let adapter = fresh_adapter(harness, None);
    fixture.reconciler(adapter).initialize(now).await.unwrap();
    assert!(harness.backend.snapshot(&old).await.is_err());
    assert!(harness.backend.snapshot(&replacement).await.is_ok());
    assert_eq!(fixture.stored(&active.id).await, active);
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn newer_unbound_generation_is_not_reclaimed_during_provisioning() {
    let fixture = inventory::MongoReconciliation::open().await;
    let harness = &fixture.harness;
    let image = runtime_image();
    let adapter = fixture.adapter(&image);
    let create = fixture.prepare_create(&image, adapter.clone()).await;
    let active = create.sandbox;
    assert_eq!(active.status, SandboxStatus::Provisioning);
    assert_eq!(
        active.in_flight_operation().unwrap().op_fence,
        create.ctx.lease.op_fence
    );
    let now = SystemTime::now();
    let pending = adapter
        .provision_runtime(&layer3_adapter::RuntimeProvisionRequest::new(
            2,
            sandbox_spec(&active, "test").unwrap(),
        ))
        .await
        .unwrap();
    fixture
        .reconciler(adapter.clone())
        .initialize(now)
        .await
        .unwrap();
    assert!(harness.backend.snapshot(&pending).await.is_ok());
    assert_eq!(adapter.runtime_inventory().await.unwrap().len(), 2);
    assert_eq!(fixture.stored(&active.id).await, active);
    fixture.close().await;
}

#[tokio::test]
async fn startup_completes_global_pagination_before_reclaiming() {
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let created = harness.create().await;
    let mut last = created.clone();
    for index in 0..205 {
        let mut sandbox = created.clone();
        sandbox.id = SandboxId(format!("sbx_paged_{index:03}"));
        sandbox.name = format!("paged-{index}");
        harness.store.create_sandbox(sandbox.clone()).await.unwrap();
        last = sandbox;
    }
    let protected = harness
        .adapter
        .provision(&sandbox_spec(&last, "test").unwrap())
        .await
        .unwrap();
    reconciler(&harness, fresh_adapter(&harness, None))
        .initialize(start_time(&created))
        .await
        .unwrap();
    assert!(harness.backend.snapshot(&protected).await.is_ok());
    assert_eq!(harness.stored(&last.id).await, last);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn settled_unbound_parents_reclaim_equal_generation_without_touching_newer_allocations() {
    for status in [
        SandboxStatus::Paused,
        SandboxStatus::Retiring,
        SandboxStatus::Retired,
    ] {
        let fixture = inventory::MongoReconciliation::open().await;
        let harness = &fixture.harness;
        let (mut current, now) = fixture.active_snapshot().await;
        let obsolete = RuntimeHandle(current.runtime.as_ref().unwrap().runtime_id.clone());
        let newer = harness
            .adapter
            .provision_runtime(&layer3_adapter::RuntimeProvisionRequest::new(
                2,
                sandbox_spec(&current, "test").unwrap(),
            ))
            .await
            .unwrap();
        current.runtime = None;
        current.status = status;
        current.work.settle(rfc3339_at(now));
        current.lifecycle.checkpoints.latest = Some(
            layer2_core::sandbox::SandboxCheckpointRef::seal(
                &layer3_adapter::CheckpointReceipt {
                    epoch: 1,
                    object_reference: "checkpoint/settled".into(),
                    sha256: "a".repeat(64),
                    writers: layer3_adapter::WriterState::Resumed,
                },
                &[],
                rfc3339_at(now),
            )
            .unwrap(),
        );
        if status == SandboxStatus::Retired {
            current.retired_at = Some(rfc3339_at(now));
        }
        fixture.seed(&current).await;
        fixture
            .reconciler(fresh_adapter(harness, None))
            .initialize(now)
            .await
            .unwrap();
        assert!(
            harness.backend.snapshot(&obsolete).await.is_err(),
            "{status:?}"
        );
        assert!(harness.backend.snapshot(&newer).await.is_ok(), "{status:?}");
        assert_eq!(fixture.stored(&current.id).await, current);
        fixture.close().await;
    }
}

#[tokio::test]
async fn equal_generation_remains_protected_before_initial_binding_publication() {
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let mut created = harness.create().await;
    let revision = created.revision;
    created.lifecycle.runtime_generation_high_water = 1;
    created.revision += 1;
    harness
        .store
        .save_sandbox(revision, created.clone())
        .await
        .unwrap();
    let pending = harness
        .adapter
        .provision_runtime(&layer3_adapter::RuntimeProvisionRequest::new(
            1,
            sandbox_spec(&created, "test").unwrap(),
        ))
        .await
        .unwrap();
    reconciler(&harness, fresh_adapter(&harness, None))
        .initialize(start_time(&created))
        .await
        .unwrap();
    assert!(harness.backend.snapshot(&pending).await.is_ok());
    assert_eq!(harness.stored(&created.id).await, created);
}

mod inventory;
pub(super) use inventory::InventoryProbe;

mod startup;
