use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use layer2_core::profiles::{WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileSnapshot};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{
    InMemorySandboxStore, SandboxStore as _, WorkspaceAdmissionStore as _, WorkspaceStore as _,
};
use layer2_core::sandbox::{
    Sandbox, SandboxHome, SandboxStatus, Workspace, WorkspaceOrigin, WorkspaceSource,
    WorkspaceStatus, WorkspaceWorkState,
};
use layer2_core::{rfc3339_at, SandboxId, SubjectId, WorkspaceId, WorkspaceProfileId};
use layer3_adapter::wire::v4::{
    InitializeWorkspaceRequest, InitializeWorkspaceResponse, RemoveWorkspaceRequest,
    RemoveWorkspaceResponse,
};
use layer3_adapter::{
    AdapterCapabilities, AgentOpenRequest, ConversationChannel, ConversationUpdate,
    HomeVolumePolicy, HomeVolumeReceipt, InspectionAdmission, ResourceReading,
    RuntimeAdoptionRequest, RuntimeHandle, RuntimeInspection, RuntimeObservation, SandboxAdapter,
    SandboxSpec,
};
use tracing::instrument::WithSubscriber as _;
use tracing_subscriber::EnvFilter;

use crate::runtime_request_audit::tests::{classify_attempt_body, LogCapture};
use crate::runtime_request_audit::{emit_started, serving_subscriber};
use crate::sandbox::workspace_worker::{
    WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies,
};

struct NoRuntimeAdapter;

#[async_trait::async_trait]
impl SandboxAdapter for NoRuntimeAdapter {
    fn capabilities(&self) -> AdapterCapabilities {
        AdapterCapabilities::default()
    }

    async fn provision(&self, _: &SandboxSpec) -> layer3_adapter::Result<RuntimeHandle> {
        panic!("Paused Delete must not provision a runtime")
    }

    async fn runtime_inventory(&self) -> layer3_adapter::Result<Vec<RuntimeObservation>> {
        panic!("Paused Delete must not inspect runtime inventory")
    }

    async fn inspect_runtime_after(
        &self,
        _: &RuntimeAdoptionRequest,
        _: &InspectionAdmission,
    ) -> layer3_adapter::Result<Option<RuntimeInspection>> {
        panic!("Paused Delete must not inspect a runtime")
    }

    async fn initialize_workspace(
        &self,
        _: &RuntimeHandle,
        _: &InitializeWorkspaceRequest,
    ) -> layer3_adapter::Result<InitializeWorkspaceResponse> {
        panic!("Paused Delete must not initialize a Workspace")
    }

    async fn remove_workspace(
        &self,
        _: &RuntimeHandle,
        _: &RemoveWorkspaceRequest,
    ) -> layer3_adapter::Result<RemoveWorkspaceResponse> {
        panic!("Paused Delete must not call remove_workspace on the runtime")
    }

    async fn reconnect_agent(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &AgentOpenRequest,
        _retained_settings: layer3_adapter::RetainedAgentSettings,
        _: &str,
        _: tokio::sync::mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<ConversationChannel> {
        panic!("Paused Delete must not reconnect an Agent")
    }

    async fn resources(&self, _: &RuntimeHandle) -> layer3_adapter::Result<ResourceReading> {
        panic!("Paused Delete must not sample runtime resources")
    }

    async fn teardown(&self, _: &RuntimeHandle) -> layer3_adapter::Result<()> {
        panic!("Paused Delete must not tear down a runtime")
    }
}

fn attach_retained_home(parent: &mut Sandbox) {
    let mut home = SandboxHome::reserve(
        &parent.id,
        HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "fixture-storage".into(),
            capacity_gib: 64,
            template_name: "fixture".into(),
            template_generation: "fixture-generation".into(),
        },
    )
    .unwrap();
    home.bind(HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "fixture-storage-reference".into(),
        storage_generation: "fixture-storage-generation".into(),
    })
    .unwrap();
    parent.lifecycle.runtime_generation_high_water = 1;
    parent.lifecycle.home = Some(Box::new(home));
}

fn make_workspace(parent: &Sandbox, id: &str, name: &str, stamp: &str) -> Workspace {
    Workspace {
        id: WorkspaceId(id.into()),
        sandbox_id: parent.id.clone(),
        owner: parent.owner.clone(),
        origin: WorkspaceOrigin::Manual,
        profile: WorkspaceProfileSnapshot {
            id: WorkspaceProfileId::generate(),
            revision: 1,
            digest: "c".repeat(64),
            content: WorkspaceProfileContent {
                location: WorkspaceLocation::Directory { name: name.into() },
                name: name.into(),
                setup_commands: Vec::new(),
                agent_profiles: Vec::new(),
            },
        },
        name: name.into(),
        path: format!("/home/cma/{name}"),
        source: WorkspaceSource::Empty,
        resolved_commit: Some("a".repeat(40)),
        status: WorkspaceStatus::Ready,
        work: WorkspaceWorkState::new(stamp.into()),
        next_worktree_number: 1,
        created_at: stamp.into(),
        ready_at: Some(stamp.into()),
        failed: None,
        removed_at: None,
        revision: 1,
    }
}

fn mark_paused(parent: &mut Sandbox, now_ms: i64) {
    parent.status = SandboxStatus::Paused;
    parent.runtime = None;
    let lease = ActiveOpLease::successor(
        None,
        "op-pause-f07".into(),
        MajorOpKind::PauseSandbox,
        "f07-audit-member".into(),
        now_ms,
    )
    .unwrap();
    parent.hydrate_operation_lease(Some(lease));
}

#[tokio::test]
async fn store_only_paused_delete_emits_zero_runtime_removal_attempts() {
    let store = Arc::new(InMemorySandboxStore::default());
    let now = SystemTime::now();
    let now_ms = i64::try_from(
        now.duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    let stamp = rfc3339_at(now);

    // Path 1: Ordinary Paused Delete settles directly in the store.
    let mut paused_parent = crate::sandbox::title_worker::tests::fixtures::sandbox();
    paused_parent.id = SandboxId("sbx_paused_f07".into());
    paused_parent.owner = SubjectId::new("owner-f07");
    paused_parent.name = "paused-direct-sandbox".into();
    attach_retained_home(&mut paused_parent);
    mark_paused(&mut paused_parent, now_ms);
    store.create_sandbox(paused_parent.clone()).await.unwrap();
    let direct_ws = make_workspace(&paused_parent, "wks_paused_f07", "paused-direct", &stamp);
    store.create_workspace(direct_ws.clone()).await.unwrap();

    // Path 2: Removing Workspace whose parent pauses before worker dispatch settles offline.
    let mut transitioning = crate::sandbox::title_worker::tests::fixtures::sandbox();
    transitioning.id = SandboxId("sbx_paused_worker_f07".into());
    transitioning.owner = SubjectId::new("owner-f07");
    transitioning.name = "paused-worker-sandbox".into();
    attach_retained_home(&mut transitioning);
    store.create_sandbox(transitioning.clone()).await.unwrap();
    let worker_ws = make_workspace(
        &transitioning,
        "wks_paused_worker_f07",
        "paused-worker",
        &stamp,
    );
    store.create_workspace(worker_ws.clone()).await.unwrap();
    let removing = store
        .begin_workspace_removal(&worker_ws.id, &worker_ws.owner, stamp.clone())
        .await
        .unwrap();
    assert_eq!(removing.status, WorkspaceStatus::Removing);
    let mut paused_after = store.get_sandbox(&transitioning.id).await.unwrap().unwrap();
    let expected_revision = paused_after.revision;
    paused_after.revision += 1;
    mark_paused(&mut paused_after, now_ms);
    store
        .save_sandbox(expected_revision, paused_after)
        .await
        .unwrap();

    let removals = Arc::new(Mutex::new(Vec::new()));
    let worker = WorkspaceWorker::new_recording_removals(
        WorkspaceWorkerDependencies {
            store: store.clone(),
            adapter: Arc::new(NoRuntimeAdapter),
        },
        WorkspaceWorkerConfig::new("f07-audit-worker", "f07-audit-deployment"),
        removals.clone(),
    );

    let capture = LogCapture::default();
    let sub = serving_subscriber(EnvFilter::new("info"), capture.clone());
    let (direct_settled, worker_ran) = async {
        emit_started();
        let direct_settled = store
            .begin_workspace_removal(&direct_ws.id, &direct_ws.owner, stamp.clone())
            .await
            .unwrap();
        let worker_ran = worker.run_one(&worker_ws.id, now).await.unwrap();
        (direct_settled, worker_ran)
    }
    .with_subscriber(sub)
    .await;

    assert_eq!(direct_settled.status, WorkspaceStatus::Removed);
    assert!(direct_settled.work_is_settled());
    assert!(worker_ran);
    let worker_settled = store.get_workspace(&worker_ws.id).await.unwrap().unwrap();
    assert_eq!(worker_settled.status, WorkspaceStatus::Removed);
    assert!(worker_settled.work_is_settled());
    assert!(removals.lock().unwrap().is_empty());

    let rendered = capture.text();
    let lines: Vec<&str> = rendered.lines().collect();
    assert_eq!(
        lines.first().copied(),
        Some("runtime_request_audit_started")
    );
    for (sb, ws) in [
        (paused_parent.id.as_str(), direct_ws.id.as_str()),
        (transitioning.id.as_str(), worker_ws.id.as_str()),
    ] {
        assert!(
            lines
                .iter()
                .all(|line| classify_attempt_body(line, sb, ws) == "unrelated"),
            "unexpected runtime removal attempt in:\n{rendered}"
        );
    }
}

#[test]
fn remove_request_binds_original_origin_and_current_fence_after_refusals() {
    use super::{removal_request, RemovalClaim, RemoveWorkspacePort, WorkspaceRemoval};
    use crate::sandbox::title_worker::tests::fixtures::{agent, sandbox};
    use layer2_core::sandbox::store::SandboxStoreError;
    use layer2_core::AgentId;

    let mut parent = sandbox();
    attach_retained_home(&mut parent);
    parent.runtime.as_mut().unwrap().boot_id = Some("a".repeat(32));
    let mut workspace = make_workspace(
        &parent,
        "wks_request",
        "request-fixture",
        &parent.created_at,
    );
    workspace.status = WorkspaceStatus::Removing;
    let initial = ActiveOpLease::successor(
        None,
        format!("workspace:{}:remove:{}", workspace.id, workspace.revision),
        MajorOpKind::RemoveWorkspace,
        "initial-holder".into(),
        0,
    )
    .unwrap();
    let lease = initial
        .take_over("current-holder".into(), initial.lease_until_ms)
        .unwrap();
    let origin = initial.originating_fence();
    let mut later = agent();
    later.id = AgentId("agt_z".into());
    later.workspace_id = workspace.id.clone();
    later.sandbox_id = parent.id.clone();
    later.owner = parent.owner.clone();
    let mut earlier = later.clone();
    earlier.id = AgentId("agt_a".into());
    let mut foreign = earlier.clone();
    foreign.workspace_id = WorkspaceId("wks_other".into());
    let mut no_home = parent.clone();
    no_home.lifecycle.home = None;
    let mut ready = workspace.clone();
    ready.status = WorkspaceStatus::Ready;
    assert!(matches!(
        removal_request(&ready, &no_home, &lease, origin, &[foreign.clone()]),
        Err(SandboxStoreError::Conflict)
    ));
    assert!(matches!(
        removal_request(&workspace, &no_home, &lease, origin, &[foreign.clone()]),
        Err(SandboxStoreError::SandboxNotReady)
    ));
    assert!(matches!(
        removal_request(&workspace, &parent, &lease, origin, &[foreign]),
        Err(SandboxStoreError::Corrupt(message)) if message == "Workspace removal child inventory is inconsistent"
    ));
    assert!(matches!(
        removal_request(&workspace, &parent, &lease, origin, &[earlier.clone(), earlier.clone()]),
        Err(SandboxStoreError::Corrupt(message)) if message == "Workspace removal child inventory is inconsistent"
    ));

    let mut wrong_kind = lease.clone();
    wrong_kind.op_kind = MajorOpKind::CreateWorkspace;
    assert!(matches!(
        removal_request(&workspace, &parent, &wrong_kind, origin, &[]),
        Err(SandboxStoreError::Conflict)
    ));

    let worker = native_removal_worker("request-worker");
    let port = WorkspaceRemoval {
        worker: &worker,
        workspace: workspace.clone(),
        now: SystemTime::UNIX_EPOCH,
    };
    let claim = RemovalClaim {
        lease,
        originating_fence: 9,
    };
    assert_ne!(claim.originating_fence, claim.lease.originating_fence());
    let mut unbooted = parent.clone();
    unbooted.runtime.as_mut().unwrap().boot_id = None;
    assert!(matches!(
        port.request(
            &(unbooted, RuntimeHandle("fixture-handle".into())),
            &claim,
            &Vec::new()
        ),
        Err(SandboxStoreError::SandboxNotReady)
    ));
    let request = port
        .request(
            &(parent.clone(), RuntimeHandle("fixture-handle".into())),
            &claim,
            &vec![later, earlier],
        )
        .unwrap();
    assert_eq!(request.authority_fence, claim.lease.op_fence);
    assert_ne!(request.authority_fence, claim.originating_fence);
    let provenance = request.provenance.unwrap();
    assert_eq!(provenance.originating_fence, claim.originating_fence);
    assert_eq!(provenance.runtime.sandbox_id, parent.id.as_str());
    assert_eq!(provenance.runtime.generation, 1);
    assert_eq!(provenance.runtime.boot_id, "a".repeat(32));
    let home = parent
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap()
        .identity()
        .unwrap();
    assert_eq!(provenance.runtime.home_identity, home);
    assert!(provenance.workspace_id.is_none());
    assert_eq!(request.request.workspace_id, workspace.id.as_str());
    assert_eq!(request.request.name, workspace.name);
    assert_eq!(
        request.request.rt_op_id,
        initial
            .effect_keys(workspace.id.as_str())
            .supervisor_operation_key("remove-workspace")
            .as_str()
    );
    let slots: Vec<_> = request
        .request
        .agent_slots
        .iter()
        .map(|slot| slot.0.as_str())
        .collect();
    assert_eq!(slots, ["agt_a", "agt_z"]);
}

#[test]
fn remove_port_budget_distinguishes_forward_time_from_expiry_and_rollback() {
    use super::{RemovalClaim, RemoveWorkspacePort, WorkspaceRemoval};
    use crate::sandbox::title_worker::tests::fixtures::sandbox;
    use layer2_core::sandbox::lifecycle::OpExecPhase;

    let worker = native_removal_worker("budget-worker");
    let parent = sandbox();
    let now = SystemTime::now();
    let mut workspace = make_workspace(&parent, "wks_budget", "budget-fixture", &rfc3339_at(now));
    workspace.status = WorkspaceStatus::Removing;
    let port = WorkspaceRemoval {
        worker: &worker,
        workspace,
        now,
    };
    let now_ms = i64::try_from(
        now.duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    let lease = ActiveOpLease::successor(
        None,
        "workspace:wks_budget:remove:1".into(),
        MajorOpKind::RemoveWorkspace,
        "budget-worker".into(),
        now_ms,
    )
    .unwrap();
    let mut claim = RemovalClaim {
        originating_fence: lease.originating_fence(),
        lease,
    };
    assert!(port
        .sample_budget(&claim)
        .is_some_and(|budget| !budget.is_zero()));
    let forward_deadline = claim.lease.deadline_at_ms;
    claim.lease.deadline_at_ms = 0;
    assert_eq!(port.sample_budget(&claim), None);
    claim.lease.deadline_at_ms = forward_deadline;
    claim.lease.phase = OpExecPhase::FencingRollback;
    assert_eq!(port.sample_budget(&claim), None);
}

fn native_removal_worker(member: &str) -> Arc<WorkspaceWorker> {
    WorkspaceWorker::new(
        WorkspaceWorkerDependencies {
            store: Arc::new(InMemorySandboxStore::default()),
            adapter: Arc::new(NoRuntimeAdapter),
        },
        WorkspaceWorkerConfig::new(member, "fixture-deployment"),
    )
}

#[test]
fn removal_parent_fields_follow_the_observed_status_owner_capture_and_archive() {
    use super::{RemoveWorkspacePort, WorkspaceRemoval};
    use crate::sandbox::title_worker::tests::fixtures::sandbox;
    use layer2_core::sandbox::retirement_archive::{
        RetirementArchiveReceipt, RetirementArchiveRequirement,
    };
    use layer2_core::sandbox::{SandboxCheckpointCapture, SandboxCheckpointCapturePhase};

    let parent = sandbox();
    let worker = native_removal_worker("parent-fields-worker");
    let workspace = make_workspace(
        &parent,
        "wks_parent_fields",
        "parent-fields-fixture",
        &parent.created_at,
    );
    let port = WorkspaceRemoval {
        worker: &worker,
        workspace,
        now: SystemTime::UNIX_EPOCH,
    };
    let observed = port.parent_fields(&parent);
    assert_eq!(observed.status, SandboxStatus::Active);
    assert_eq!(observed.owner, parent.owner.as_str());
    assert!(!observed.capturing && !observed.archive_pending);

    let mut changed = parent.clone();
    changed.status = SandboxStatus::Paused;
    changed.runtime = None;
    changed.owner = SubjectId::new("replacement-owner");
    let observed = port.parent_fields(&changed);
    assert_eq!(observed.status, SandboxStatus::Paused);
    assert_eq!(observed.owner, "replacement-owner");
    assert!(!observed.capturing && !observed.archive_pending);

    let mut capturing = parent.clone();
    capturing.lifecycle.checkpoint_capture = Some(SandboxCheckpointCapture {
        capture_id: "capture-fixture".into(),
        started_at: parent.created_at.clone(),
        runtime: parent.runtime.clone().unwrap(),
        checkpoint_epoch: 1,
        phase: SandboxCheckpointCapturePhase::Capture,
        work: serde_json::from_value(serde_json::json!({
            "ready_at": parent.created_at,
            "next_fence": 1,
            "attempts": 0,
        }))
        .unwrap(),
    });
    let observed = port.parent_fields(&capturing);
    assert!(observed.capturing && !observed.archive_pending);

    let mut archiving = parent.clone();
    archiving.status = SandboxStatus::Retiring;
    archiving.lifecycle.retirement_archive = Some(RetirementArchiveRequirement {
        format: 1,
        operation_id: "00000000-0000-0000-0000-000000000001".into(),
        plan_sha256: "a".repeat(64),
        source_sha256: "b".repeat(64),
        exclusion_sha256: "c".repeat(64),
        verified: None,
    });
    let observed = port.parent_fields(&archiving);
    assert!(!observed.capturing && observed.archive_pending);
    archiving
        .lifecycle
        .retirement_archive
        .as_mut()
        .unwrap()
        .verified = Some(RetirementArchiveReceipt {
        manifest_sha256: "c".repeat(64),
        custody_sha256: "d".repeat(64),
        verification_sha256: "e".repeat(64),
    });
    assert!(!port.parent_fields(&archiving).archive_pending);
}

#[tokio::test(start_paused = true)]
async fn removal_port_checks_all_captured_parents_and_refuses_closed_authority() {
    use super::{RemovalAuthority, RemoveWorkspacePort, WorkspaceRemoval};
    use crate::sandbox::title_worker::tests::fixtures::sandbox;
    use layer2_core::sandbox::store::{ClaimedWork, SandboxStoreError, WorkAuthority, WorkLeaseGrant};

    let parent = sandbox();
    let mut changed = parent.clone();
    changed.credential.key_generation += 1;
    let worker = native_removal_worker("parent-authority-worker");
    let mut workspace = make_workspace(
        &parent,
        "wks_parent_authority",
        "parent-authority-fixture",
        &parent.created_at,
    );
    workspace.status = WorkspaceStatus::Removing;
    let port = WorkspaceRemoval {
        worker: &worker,
        workspace: workspace.clone(),
        now: SystemTime::UNIX_EPOCH,
    };

    let authority = |parent: &Sandbox| {
        WorkAuthority::new(
            ClaimedWork::Workspace(Box::new(workspace.clone())),
            tokio::time::Instant::now(),
        )
        .with_parent(parent.clone())
        .unwrap()
    };
    let matching = authority(&parent);
    let different = authority(&changed);
    let renew = || async { WorkLeaseGrant::new("2027-01-02T12:00:15Z".into(), 15_000).map(Some) };

    matching
        .run(
            async {
                assert!(matches!(
                    port.parent_authority(&parent),
                    RemovalAuthority::Current
                ));
                assert_eq!(port.check_work_authority(), Ok(()));

                different
                    .run(
                        async {
                            assert!(matches!(
                                port.parent_authority(&parent),
                                RemovalAuthority::ParentChanged
                            ));
                            assert!(matches!(
                                port.parent_authority(&changed),
                                RemovalAuthority::ParentChanged
                            ));
                            assert_eq!(port.check_work_authority(), Ok(()));
                            Ok(())
                        },
                        renew,
                    )
                    .await?;

                // Completing a nested scope on the same lease closes the
                // shared validity while the outer scope still holds its snapshot.
                matching.run(async { Ok(()) }, renew).await?;
                assert!(matches!(
                    port.parent_authority(&changed),
                    RemovalAuthority::Expired
                ));
                assert_eq!(port.check_work_authority(), Err(SandboxStoreError::Conflict));
                Ok(())
            },
            renew,
        )
        .await
        .unwrap();
}
