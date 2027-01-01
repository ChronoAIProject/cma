use super::*;

use super::native_suspension_tests::runtime_image as pinned_runtime_image;
use crate::sandbox::reconciliation::SandboxReconciler;
use crate::sandbox::runtime_mapping::sandbox_spec;

const RECONCILIATION_NEW_IMAGE: &str = "registry.example/runtime@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const RECONCILIATION_ROLLBACK_IMAGE: &str = "registry.example/runtime@sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";

fn reconciler(harness: &Harness, adapter: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>) -> SandboxReconciler {
    SandboxReconciler::new(
        harness.store.clone(),
        adapter,
        Arc::new(harness.policy.clone()),
        "test".into(),
    )
}

fn fresh_adapter(harness: &Harness, image: Option<&str>) -> Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>> {
    let mut spec = CodexSandboxSpec::default();
    if let Some(image) = image {
        spec.deployment.image.uri = image.into();
    }
    Arc::new(CodexAdapter::with_backend(harness.backend.clone(), spec))
}

struct PendingCreate {
    ctx: crate::sandbox::worker::fenced_timeout::OperationContext,
    sandbox: Sandbox,
    custody: crate::store::MongoSandboxCredentialStore,
}

async fn assert_only_bound_status_reads(
    backend: &InMemoryHostedBackend,
    before: &[(RuntimeHandle, RequestFrame)],
    sandboxes: &[&Sandbox],
) {
    let after = backend.requests().await;
    assert!(after.starts_with(before));
    let added = &after[before.len()..];
    assert!(!added.is_empty());
    let expected: Vec<_> = sandboxes
        .iter()
        .map(|sandbox| {
            let binding = sandbox.runtime.as_ref().unwrap();
            let home = sandbox
                .lifecycle
                .home
                .as_ref()
                .unwrap()
                .attachment()
                .unwrap();
            (
                RuntimeHandle(binding.runtime_id.clone()),
                RequestFrame::RuntimeStatus(layer3_adapter::RuntimeStatusRequest {
                    sandbox_id: sandbox.id.to_string(),
                    generation: binding.provision_generation.unwrap(),
                    home_identity: home.identity().unwrap(),
                }),
            )
        })
        .collect();
    assert!(
        added.iter().all(|request| expected.contains(request)),
        "{added:?}"
    );
    assert!(
        expected.iter().all(|request| added.contains(request)),
        "{added:?}"
    );
}

fn assert_retired_boot_refused(
    recovered: &Sandbox,
    source: &layer2_core::sandbox::RuntimeBinding,
    home: &layer2_core::sandbox::SandboxHome,
) {
    let old_boot: layer3_adapter::RuntimeStatus = serde_json::from_value(serde_json::json!({
        "sandbox_id": recovered.id.as_str(), "generation": source.provision_generation.unwrap(),
        "home_identity": home.attachment().unwrap().identity().unwrap(), "boot_id": source.boot_id.as_deref().unwrap(),
        "installation_ready": true, "credential_ready": true, "restore_pending": false, "agent_processes": 0,
    })).unwrap();
    assert!(!matches!(
        recovered.runtime_process_matches(&old_boot),
        Ok(true)
    ));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn runtime_loss_restores_verified_home_and_holds_historical_unknowns() {
    fenced::runtime_loss_restores_verified_home_and_holds_historical_unknowns().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn startup_and_reconciliation_retain_the_persisted_image_across_upgrade_and_rollback() {
    let fixture = fenced::MongoReconciliation::open().await;
    let harness = &fixture.harness;
    let (active, now) = fixture.active().await;
    let adapter = fixture.adapter(RECONCILIATION_NEW_IMAGE);
    let runtime = RuntimeHandle(active.runtime.as_ref().unwrap().runtime_id.clone());
    assert!(adapter.resources(&runtime).await.is_err());
    let reconciler = fixture.reconciler(adapter.clone());
    reconciler.initialize(now).await.unwrap();
    assert_eq!(fixture.stored(&active.id).await, active);
    adapter.resources(&runtime).await.unwrap();

    let before_requests = harness.backend.requests().await;
    let snapshot = harness.backend.snapshot(&runtime).await.unwrap();
    for tick in 0..4 {
        reconciler
            .run_due(now + Duration::from_secs(tick * 15))
            .await
            .unwrap();
        assert_eq!(fixture.stored(&active.id).await, active);
        assert_eq!(adapter.runtime_inventory().await.unwrap().len(), 1);
    }
    assert_only_bound_status_reads(&harness.backend, &before_requests, &[&active]).await;
    assert_eq!(harness.backend.snapshot(&runtime).await.unwrap(), snapshot);

    let before_requests = harness.backend.requests().await;
    let rollback = fixture.adapter(RECONCILIATION_ROLLBACK_IMAGE);
    fixture
        .reconciler(rollback.clone())
        .run_due(now + Duration::from_secs(60))
        .await
        .unwrap();
    assert_eq!(fixture.stored(&active.id).await, active);
    assert_only_bound_status_reads(&harness.backend, &before_requests, &[&active]).await;
    assert_eq!(harness.backend.snapshot(&runtime).await.unwrap(), snapshot);
    rollback.resources(&runtime).await.unwrap();
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn new_allocations_use_the_new_image_while_both_cohorts_survive_rollback() {
    let fixture = fenced::MongoReconciliation::open().await;
    let harness = &fixture.harness;
    let (retained, now) = fixture.active().await;
    let old_runtime = RuntimeHandle(retained.runtime.as_ref().unwrap().runtime_id.clone());
    let old_snapshot = harness.backend.snapshot(&old_runtime).await.unwrap();
    let new_image = RECONCILIATION_NEW_IMAGE;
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

    for adapter in [upgraded, fixture.adapter(&pinned_runtime_image())] {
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
        assert_only_bound_status_reads(
            &harness.backend,
            &before_requests,
            &[&retained, &allocated],
        )
        .await;
        assert_eq!(adapter.runtime_inventory().await.unwrap().len(), 2);
    }
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn startup_during_install_continues_on_the_adopted_old_image() {
    let fixture = fenced::MongoReconciliation::open().await;
    let harness = &fixture.harness;
    harness.backend.record_credential_requests();
    let old_image = pinned_runtime_image();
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
    let adapter = fixture.adapter(RECONCILIATION_NEW_IMAGE);
    fixture
        .reconciler(adapter.clone())
        .initialize(now)
        .await
        .unwrap();
    let active = fixture
        .finish_create(pending, RECONCILIATION_NEW_IMAGE, adapter.clone())
        .await;
    assert_eq!(active.status, SandboxStatus::Active);
    assert_eq!(active.runtime, installing.runtime);
    assert_eq!(adapter.runtime_inventory().await.unwrap().len(), 1);
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn missing_runtime_without_checkpoint_is_held_until_loss_is_confirmed() {
    use layer2_core::sandbox::store::{
        SandboxReconciliationStore, SandboxRuntimeLossOutcome, SandboxRuntimeLossRequest,
    };
    let fixture = fenced::MongoReconciliation::open().await;
    let harness = &fixture.harness;
    let (mut active, _initial_now) = fixture.active_snapshot().await;
    active.lifecycle.home = None;
    active.runtime.as_mut().unwrap().boot_id = None;
    fixture.seed(&active).await;
    let runtime = RuntimeHandle(active.runtime.as_ref().unwrap().runtime_id.clone());
    harness.adapter.teardown(&runtime).await.unwrap();
    fixture.homes.0.lock().unwrap().clear();
    let durable = stamp_time(&active.updated_at);
    if let Ok(delay) = durable
        .duration_since(SystemTime::now())
        .map(|delay| delay + Duration::from_millis(10))
    {
        tokio::time::sleep(delay).await;
    }
    let now = SystemTime::now();
    let reconciler = fixture.reconciler(fixture.adapter(&pinned_runtime_image()));
    reconciler.initialize(now).await.unwrap();
    assert!(reconciler.binding_is_held(&active.id));
    assert_eq!(fixture.stored(&active.id).await, active);

    // A missing inspection leaves custody intact. Confirmed loss goes through the
    // transaction that resolves the Sandbox and its work together.
    assert_eq!(
        fixture
            .store
            .recover_runtime_loss(SandboxRuntimeLossRequest {
                sandbox_id: active.id.clone(),
                expected_revision: active.revision,
                expected_lease: active.operation_lease().cloned(),
                expected_runtime: active.runtime.clone(),
                native_retirement_finality: false,
                retain_runtime: false,
                interruption_cause: Default::default(),
                observed_at: rfc3339_at(now),
            })
            .await
            .unwrap(),
        SandboxRuntimeLossOutcome::Failed
    );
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
    Box::pin(inventory::exercise_live_inactivity_policy()).await;
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn continuous_reconciliation_respects_pinned_roster_for_inactivity_pause() {
    crate::dependency_test_support::on_test_stack(|| async {
        // Independent fixtures: the missing slot first, then the complete roster.
        for complete in [false, true] {
            pinned_inactivity::exercise_pinned_roster_inactivity(complete).await;
        }
    });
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
    let fixture = fenced::MongoReconciliation::open().await;
    let harness = &fixture.harness;
    harness.backend.record_credential_requests();
    let (mut active, now) = fixture.active_snapshot().await;
    let old = RuntimeHandle(active.runtime.as_ref().unwrap().runtime_id.clone());
    let replacement = fixture.ready_successor(&mut active, &old).await;
    fixture.seed(&active).await;
    let adapter = fixture.adapter(&pinned_runtime_image());
    fixture.reconciler(adapter).initialize(now).await.unwrap();
    assert!(harness.backend.snapshot(&old).await.is_err());
    assert!(harness.backend.snapshot(&replacement).await.is_ok());
    assert_eq!(fixture.stored(&active.id).await, active);
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn newer_unbound_generation_is_not_reclaimed_during_provisioning() {
    let fixture = fenced::MongoReconciliation::open().await;
    let harness = &fixture.harness;
    let image = pinned_runtime_image();
    let adapter = fixture.adapter(&image);
    let create = fixture.prepare_create(&image, adapter.clone()).await;
    let active = create.sandbox;
    assert_eq!(active.status, SandboxStatus::Provisioning);
    assert_eq!(
        active.in_flight_operation().unwrap().op_fence,
        create.ctx.lease.op_fence
    );
    let now = SystemTime::now();
    let (_, pending) = fixture.provision_next(&active, adapter.as_ref()).await;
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
        let fixture = fenced::MongoReconciliation::open().await;
        let harness = &fixture.harness;
        let (mut current, now) = fixture.active_snapshot().await;
        let obsolete = RuntimeHandle(current.runtime.as_ref().unwrap().runtime_id.clone());
        let (_, newer) = fixture
            .provision_next(&current, harness.adapter.as_ref())
            .await;
        current.runtime = None;
        current.lifecycle.home = None;
        fixture.homes.0.lock().unwrap().clear();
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
            .reconciler(fixture.adapter(&pinned_runtime_image()))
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

mod fenced;
mod inactivity_worker_stack_tests;
mod inventory;
mod pinned_inactivity;
pub(super) use inventory::InventoryProbe;

mod startup;
