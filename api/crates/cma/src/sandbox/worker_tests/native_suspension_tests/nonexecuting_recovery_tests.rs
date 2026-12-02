use super::*;
use layer2_core::profiles::WorkspaceProfileSnapshot;
use layer2_core::sandbox::store::{SandboxReconciliationStore, SandboxRuntimeLossRequest};
use layer2_core::sandbox::work_retry::WORK_RETRY_EXTERNAL_BUDGET;
use layer2_core::sandbox::{
    SandboxLifecycleResult, SandboxRuntimeUpdateService, SandboxUnpublishedRecoveryRequest,
    SandboxUnpublishedRecoveryVerifier, Workspace, WorkspaceOrigin, WorkspaceSource,
    WorkspaceStatus, WorkspaceWorkState,
};
use layer2_core::{Authorization, Caller, Capability};

#[path = "nonexecuting_recovery_tests/fenced_native.rs"]
pub(in crate::sandbox::worker_tests) mod fenced_native;
use fenced_native::FencedNativeFixture;

const TARGET: &str = "registry.example/runtime@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn assert_same_recovery_operation(original: &Sandbox, current: &Sandbox, phase: OpExecPhase) {
    let admitted = original.operation_lease().unwrap();
    let observed = current.operation_lease().unwrap();
    assert_eq!(observed.op_id, admitted.op_id);
    assert_eq!(observed.op_kind, MajorOpKind::UpdateSandboxImage);
    assert_eq!(observed.op_kind, admitted.op_kind);
    assert_eq!(observed.originating_fence(), admitted.originating_fence());
    assert_eq!(observed.deadline_at_ms, admitted.deadline_at_ms);
    assert!(observed.op_fence >= admitted.op_fence);
    assert_eq!(observed.phase, phase);
}

async fn admitted() -> (FencedNativeFixture, Sandbox, Workspace, SystemTime) {
    admitted_generation(None).await
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn refused_quiescence_fences_same_runtime_update_and_owner_retry_cannot_replace_its_proof() {
    let (fixture, admitted, _, mut now) = admitted().await;
    fixture
        .provider
        .backend
        .nonexecuting
        .store(false, Ordering::SeqCst);
    for attempt in 0..=WORK_RETRY_EXTERNAL_BUDGET {
        let scheduled = fixture.stored(&admitted.id).await;
        now = now.max(stamp_time(&scheduled.work.ready_at));
        fixture.step(&admitted.id, now, TARGET).await;
        let current = fixture.stored(&admitted.id).await;
        assert_eq!(current.lifecycle.home, admitted.lifecycle.home);
        assert_eq!(
            current.lifecycle.suspended_runtime,
            admitted.lifecycle.suspended_runtime
        );
        assert_eq!(
            current.lifecycle.unpublished_recovery,
            admitted.lifecycle.unpublished_recovery
        );
        let phase = if attempt < WORK_RETRY_EXTERNAL_BUDGET {
            OpExecPhase::Executing
        } else {
            OpExecPhase::FencingRollback
        };
        assert_same_recovery_operation(&admitted, &current, phase);
        assert!(current.runtime.is_none());
        assert!(current.work.lease.is_none());
        if attempt < WORK_RETRY_EXTERNAL_BUDGET {
            assert_eq!(
                current.in_flight_operation().unwrap().op_kind,
                MajorOpKind::UpdateSandboxImage
            );
            assert!(current.runtime_update_request().unwrap().failure.is_none());
            assert_eq!(fixture.retry_state(&admitted.id).await.0, attempt + 1);
        }
    }
    let parked = fixture.stored(&admitted.id).await;
    assert!(parked.runtime_update_request().unwrap().failure.is_some());
    assert_eq!(
        parked
            .runtime_update_request()
            .unwrap()
            .failure
            .as_ref()
            .unwrap()
            .class,
        "terminal_validation"
    );
    let result = SandboxLifecycleResult::observe(&parked, None, now, true).unwrap();
    assert_eq!(
        result.operation_id.as_deref(),
        Some(parked.operation_lease().unwrap().op_id.as_str())
    );
    assert!(result.continuing);
    assert_ne!(result.code, Some("runtime_update_parked"));
    assert!(!fixture
        .provider
        .backend
        .calls
        .snapshot()
        .iter()
        .any(|call| matches!(
            call.as_str(),
            "suspend" | "resume" | "upgrade" | "delete-retained"
        )));

    let service = SandboxRuntimeUpdateService::new(fixture.store.clone(), TARGET.into());
    let caller = Caller {
        subject: parked.owner.clone(),
        authorization: Authorization::new([Capability::UseOwnSandboxes]),
    };
    assert!(service.request(&caller, &parked.id, TARGET).await.is_err());
    assert_eq!(fixture.stored(&parked.id).await, parked);
    fixture.finish().await;
}

#[path = "pause_recovery_tests.rs"]
mod pause_recovery_tests;
#[path = "quiescence_recovery_tests.rs"]
mod quiescence_recovery_tests;

pub(super) async fn stalled(
    provider_generation: Option<u64>,
) -> (
    Fixture,
    layer2_core::sandbox::SandboxUnpublishedRecoverySnapshot,
    Workspace,
    SystemTime,
) {
    let f = Fixture::native().await;
    let created = f.harness.create().await;
    let mut now = start_time(&created);
    let active = f
        .drive(
            &created.id,
            &mut now,
            SandboxStatus::Active,
            &runtime_image(),
        )
        .await;
    let (snapshot, workspace) = prepare_stalled(
        &*f.harness.store,
        &f.backend,
        active,
        now,
        provider_generation,
    )
    .await;
    (f, snapshot, workspace, now)
}

pub(super) async fn fenced_stalled(
    provider_generation: Option<u64>,
) -> (
    FencedNativeFixture,
    layer2_core::sandbox::SandboxUnpublishedRecoverySnapshot,
    Workspace,
    SystemTime,
) {
    let f = FencedNativeFixture::new().await;
    let created = f.create().await;
    let active = f
        .drive(&created.id, SandboxStatus::Active, &runtime_image())
        .await;
    let now = SystemTime::now();
    let (snapshot, workspace) = prepare_stalled(
        &*f.store,
        &f.provider.backend,
        active,
        now,
        provider_generation,
    )
    .await;
    (f, snapshot, workspace, now)
}

async fn prepare_stalled<S>(
    store: &S,
    backend: &NativeBackend,
    active: Sandbox,
    now: SystemTime,
    provider_generation: Option<u64>,
) -> (
    layer2_core::sandbox::SandboxUnpublishedRecoverySnapshot,
    Workspace,
)
where
    S: SandboxReconciliationStore + WorkspaceStore,
{
    let stamp = rfc3339_at(now);
    let workspace = Workspace {
        id: layer2_core::WorkspaceId::generate(),
        sandbox_id: active.id.clone(),
        owner: active.owner.clone(),
        origin: WorkspaceOrigin::Manual,
        profile: WorkspaceProfileSnapshot {
            id: WorkspaceProfileId::generate(),
            revision: 1,
            digest: "a".repeat(64),
            content: WorkspaceProfileContent {
                name: "project".into(),
                location: WorkspaceLocation::Directory {
                    name: "project".into(),
                },
                setup_commands: vec![],
                agent_profiles: vec![],
            },
        },
        name: "project".into(),
        path: "/home/cma/project".into(),
        source: WorkspaceSource::Empty,
        resolved_commit: None,
        status: WorkspaceStatus::Preparing,
        work: WorkspaceWorkState::new(stamp.clone()),
        next_worktree_number: 1,
        created_at: stamp.clone(),
        ready_at: None,
        failed: None,
        removed_at: None,
        revision: 1,
    };
    store.create_workspace(workspace.clone()).await.unwrap();
    let active = store.get_sandbox(&active.id).await.unwrap().unwrap();
    store
        .recover_runtime_loss(SandboxRuntimeLossRequest {
            sandbox_id: active.id.clone(),
            expected_revision: active.revision,
            expected_runtime: active.runtime.clone(),
            native_retirement_finality: false,
            retain_runtime: true,
            interruption_cause: Default::default(),
            observed_at: stamp.clone(),
        })
        .await
        .unwrap();
    // Reproduce the old persisted revival: source generation 1 remains in its
    // original provider object while generation 2 is reserved but never applied.
    let current = store.get_sandbox(&active.id).await.unwrap().unwrap();
    let mut reserved = current.clone();
    let lease = reserved.in_flight_operation().unwrap().clone();
    let source = reserved.retained_home_recovery().unwrap();
    reserved.verify_revive_home(source, &lease).unwrap();
    let generation = reserved.lifecycle.runtime_generation_high_water;
    assert_eq!(generation, 2);
    assert!(reserved.lifecycle.runtime_provision.is_none());
    // Native loss admission already allocates generation 2. Model the historical
    // persisted reservation at that exact generation without allocating again.
    reserved.lifecycle.runtime_provision =
        Some(layer2_core::sandbox::SandboxRuntimeProvisionReservation {
            operation_id: lease.op_id.clone(),
            generation,
        });
    reserved.work.reset_schedule(stamp.clone());
    reserved.updated_at = stamp.clone();
    reserved.revision += 1;
    reserved.validate().unwrap();
    store
        .save_sandbox(current.revision, reserved.clone())
        .await
        .unwrap();
    let revision = reserved.revision;
    reserved
        .retry_lifecycle(stamp.clone(), &lease.owner_member, lease.op_fence, stamp)
        .unwrap();
    assert_eq!(reserved.in_flight_operation(), Some(&lease));
    store.save_sandbox(revision, reserved).await.unwrap();
    backend.nonexecuting.store(true, Ordering::SeqCst);
    let snapshot = store
        .unpublished_runtime_recovery_snapshot(&active.id)
        .await
        .unwrap();
    assert!(snapshot.agents.is_empty());
    assert_eq!(snapshot.runtime_generation().unwrap(), 1);
    assert_eq!(snapshot.sandbox.lifecycle.runtime_generation_high_water, 2);
    if let Some(generation) = provider_generation {
        let spec =
            crate::sandbox::runtime_mapping::sandbox_spec(&snapshot.sandbox, "test").unwrap();
        let request = CodexSandboxSpec::default()
            .deployment
            .render_runtime(&spec, generation)
            .unwrap();
        backend.stage_reserved_request(request).await;
    }
    (snapshot, workspace)
}

pub(super) async fn admitted_generation(
    provider_generation: Option<u64>,
) -> (FencedNativeFixture, Sandbox, Workspace, SystemTime) {
    let (f, snapshot, workspace, now) = fenced_stalled(provider_generation).await;
    let original_home = snapshot.sandbox.lifecycle.home.clone();
    let verifier = crate::sandbox::unpublished_recovery::UnpublishedRuntimeRecovery::new(
        f.adapter(TARGET),
        "test".into(),
    );
    let proof = verifier.verify(&snapshot).await.unwrap();
    assert!(proof.boot_id.is_none());
    let next = f
        .store
        .admit_unpublished_runtime_recovery(SandboxUnpublishedRecoveryRequest {
            snapshot,
            proof,
            target_runtime_version: TARGET.into(),
            released_runtime: None,
            automatic: false,
            requested_at: rfc3339_at(now),
        })
        .await
        .unwrap();
    assert_eq!(next.lifecycle.home, original_home);
    assert_eq!(next.lifecycle.runtime_generation_high_water, 2);
    (f, next, workspace, now)
}

/// Commit only the real guarded quiescence receipt before the provider
/// transition. The registered worker can then resume from this boundary.
async fn record_quiescence(f: &FencedNativeFixture, admitted: &Sandbox) -> Sandbox {
    let ctx = f.context(&admitted.id).await;
    let current = f.stored(&admitted.id).await;
    assert_eq!(current, *admitted);
    f.worker(TARGET)
        .quiesce_unpublished_runtime(&f.store, &ctx, current, SystemTime::now())
        .await
        .unwrap();
    let recorded = f.stored(&admitted.id).await;
    assert!(recorded
        .lifecycle
        .unpublished_recovery
        .as_ref()
        .unwrap()
        .quiescence
        .is_some());
    assert_same_recovery_operation(admitted, &recorded, OpExecPhase::Executing);
    assert!(!f
        .provider
        .backend
        .calls
        .snapshot()
        .contains(&"suspend".into()));
    recorded
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn no_agent_crashloop_recovery_keeps_original_home_pending_workspace_and_reserved_floor() {
    let (f, admitted, workspace, _) = admitted().await;
    let recorded = record_quiescence(&f, &admitted).await;
    assert!(recorded
        .lifecycle
        .unpublished_recovery
        .as_ref()
        .unwrap()
        .quiescence
        .is_some());
    assert!(!f
        .provider
        .backend
        .calls
        .snapshot()
        .contains(&"suspend".into()));
    f.provider
        .backend
        .lose_suspend
        .store(true, Ordering::SeqCst);
    f.provider.backend.lose_resume.store(true, Ordering::SeqCst);
    let restored = f.drive(&admitted.id, SandboxStatus::Active, TARGET).await;
    assert_eq!(restored.lifecycle.home, admitted.lifecycle.home);
    assert!(restored.lifecycle.paused_notice.is_none());
    assert!(restored.lifecycle.unpublished_recovery.is_none());
    let runtime = restored.runtime.as_ref().unwrap();
    assert_eq!(
        runtime.runtime_id,
        admitted
            .lifecycle
            .suspended_runtime
            .as_ref()
            .unwrap()
            .runtime_id
    );
    assert_eq!(runtime.provision_generation, Some(3));
    assert_eq!(runtime.runtime_version, TARGET);
    assert_eq!(
        f.store.get_workspace(&workspace.id).await.unwrap().unwrap(),
        workspace
    );
    let calls = f.provider.backend.calls.snapshot();
    let suspend = calls.iter().position(|call| call == "suspend").unwrap();
    assert_eq!(calls[suspend - 1], "inspect-nonexecuting");
    assert!(calls.contains(&"verify-suspended".into()));
    assert!(calls.contains(&"resume-replay".into()));
    assert!(!calls.contains(&"delete-retained".into()));
    assert_eq!(calls.iter().filter(|call| *call == "create").count(), 1);
    f.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn changed_or_running_container_after_receipt_never_authorizes_suspension() {
    for running in [false, true] {
        let (f, admitted, workspace, _) = admitted().await;
        let recorded = record_quiescence(&f, &admitted).await;
        if running {
            f.provider
                .backend
                .run_before_suspend
                .store(true, Ordering::SeqCst);
        } else {
            f.provider
                .backend
                .change_before_suspend
                .store(true, Ordering::SeqCst);
        }
        f.step(&admitted.id, SystemTime::now(), TARGET).await;
        assert!(!f
            .provider
            .backend
            .change_before_suspend
            .load(Ordering::SeqCst));
        assert!(!f.provider.backend.run_before_suspend.load(Ordering::SeqCst));
        let after = f.stored(&admitted.id).await;
        assert_eq!(
            after.lifecycle.unpublished_recovery,
            recorded.lifecycle.unpublished_recovery
        );
        assert_eq!(after.lifecycle.home, admitted.lifecycle.home);
        assert_eq!(
            after.lifecycle.suspended_runtime,
            admitted.lifecycle.suspended_runtime
        );
        assert!(after.runtime.is_none());
        assert!(!f
            .provider
            .backend
            .calls
            .snapshot()
            .contains(&"suspend".into()));
        assert_eq!(
            f.store.get_workspace(&workspace.id).await.unwrap().unwrap(),
            workspace
        );
        let permit_version = || async {
            let row = f
                .database()
                .collection::<mongodb::bson::Document>("sandboxes")
                .find_one(mongodb::bson::doc! {"_id": admitted.id.as_str()})
                .await
                .unwrap()
                .unwrap();
            row.get_document("op_image_update_suspend_original")
                .unwrap()
                .get_document("transition")
                .unwrap()
                .get_str("resource_version")
                .unwrap()
                .to_owned()
        };
        let refused_version = permit_version().await;
        let observed_version = f
            .provider
            .backend
            .proof_revision
            .load(Ordering::SeqCst)
            .to_string();
        assert_eq!(refused_version == observed_version, running);
        // A later safe observation may refresh the stopped witness, but retains
        // the original admitted runtime/request/home and generation floor.
        f.provider
            .backend
            .nonexecuting
            .store(true, Ordering::SeqCst);
        let restored = f.drive(&admitted.id, SandboxStatus::Active, TARGET).await;
        assert_eq!(permit_version().await, observed_version);
        assert_eq!(
            f.provider
                .backend
                .calls
                .snapshot()
                .iter()
                .filter(|call| call.as_str() == "suspend")
                .count(),
            1
        );
        assert_eq!(restored.lifecycle.home, admitted.lifecycle.home);
        assert_eq!(
            restored.runtime.as_ref().unwrap().provision_generation,
            Some(3)
        );
        f.finish().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn recovered_sandbox_serves_while_interrupted_workspace_parks_terminally() {
    use crate::sandbox::workspace_worker::{
        WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies,
    };
    let (f, admitted, workspace, mut now) = admitted().await;
    let active = f.drive(&admitted.id, SandboxStatus::Active, TARGET).await;
    f.provider
        .backend
        .interrupted_workspace
        .store(true, Ordering::SeqCst);
    let worker = WorkspaceWorker::new(
        WorkspaceWorkerDependencies {
            store: f.store.clone(),
            adapter: f.adapter(TARGET),
        },
        WorkspaceWorkerConfig::new("workspace-after-recovery", "test"),
    );
    now += Duration::from_secs(6);
    assert!(worker.run_one(&workspace.id, now).await.unwrap());
    let failed = f.store.get_workspace(&workspace.id).await.unwrap().unwrap();
    assert_eq!(failed.status, WorkspaceStatus::Failed);
    assert!(failed.work_is_settled());
    assert!(failed.work.lease.is_none());
    assert_eq!(
        failed.failed.as_ref().unwrap().class,
        "workspace_runtime_rejected"
    );
    assert!(!worker
        .run_one(&workspace.id, now + Duration::from_secs(60))
        .await
        .unwrap());
    assert_eq!(f.stored(&active.id).await.status, SandboxStatus::Active);
    assert_eq!(
        f.provider
            .backend
            .calls
            .snapshot()
            .iter()
            .filter(|call| *call == "workspace-indeterminate")
            .count(),
        1
    );
    f.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn nonexecuting_refresh_refuses_changed_admitted_source_or_plan_digest() {
    let (f, admitted, _, _) = admitted().await;
    let proof = &admitted
        .lifecycle
        .unpublished_recovery
        .as_ref()
        .unwrap()
        .proof;
    let source = crate::sandbox::runtime_attachment::retained_runtime_request(
        &admitted,
        admitted.lifecycle.suspended_runtime.as_deref().unwrap(),
        "test",
    )
    .unwrap();
    let original = layer3_adapter::NonexecutingRecoveryVerification {
        source,
        provider_plan: proof.provider_plan.clone(),
        provider_plan_sha256: proof.provider_plan_sha256.clone(),
    };
    let adapter = f.adapter(TARGET);
    let recovery = adapter.runtime_recovery().unwrap();
    for field in ["handle", "request_sha256", "home_identity", "unknown_field"] {
        let mut changed = original.clone();
        changed.provider_plan[field] = serde_json::json!("changed");
        changed.provider_plan_sha256 =
            layer2_core::sandbox::SandboxUnpublishedRecoveryProof::provider_plan_digest(
                &changed.provider_plan,
            )
            .unwrap();
        assert!(
            recovery
                .verify_nonexecuting_recovery(&changed)
                .await
                .is_err(),
            "{field}"
        );
    }
    let mut changed = original;
    changed.provider_plan_sha256 = "0".repeat(64);
    assert!(recovery
        .verify_nonexecuting_recovery(&changed)
        .await
        .is_err());
    assert!(!f
        .provider
        .backend
        .calls
        .snapshot()
        .contains(&"suspend".into()));
    f.finish().await;
}
