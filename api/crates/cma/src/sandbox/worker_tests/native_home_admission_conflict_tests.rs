use super::*;
use layer2_core::profiles::{
    content_digest, AgentProfileContent, AgentProfileSnapshot, PermissionLevel, ThinkingEffort,
};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{
    AgentAdmission, AgentAdmissionStore, WorkspaceAdmission, WorkspaceAdmissionKind,
    WorkspaceAdmissionStore, WorkspaceStore,
};
use layer2_core::sandbox::{
    AgentOrigin, AgentStatus, Workspace, WorkspaceOrigin, WorkspaceSource, WorkspaceStatus,
    WorkspaceWorkState, WorktreeStatus,
};
use layer2_core::{AgentId, AgentProfileId, RuntimeCapabilities, RuntimeCapability, WorktreeId};

use crate::sandbox::worker_tests::execution_tests::k1_cold::ColdFixture;

async fn admit_early_agent(fixture: &ColdFixture, parent: &Sandbox, at: String) {
    let store = &fixture.mongo.store;
    let (_, workspace_id, profile) = store
        .read_cold_create_workspace(&fixture.context)
        .await
        .unwrap()
        .unwrap();
    let workspace = Workspace {
        id: workspace_id,
        sandbox_id: parent.id.clone(),
        owner: parent.owner.clone(),
        origin: WorkspaceOrigin::SandboxProfile { index: 0 },
        name: profile.content.name.clone(),
        path: "/home/cma/project-0".into(),
        profile,
        source: WorkspaceSource::Empty,
        resolved_commit: None,
        status: WorkspaceStatus::Preparing,
        work: WorkspaceWorkState::new(at.clone()),
        next_worktree_number: 1,
        created_at: at.clone(),
        ready_at: None,
        failed: None,
        removed_at: None,
        revision: 1,
    };
    store
        .admit_workspace(WorkspaceAdmission {
            binding: None,
            workspace: workspace.clone(),
            kind: WorkspaceAdmissionKind::SandboxProfile,
            event_at: at.clone(),
        })
        .await
        .unwrap();
    let content = AgentProfileContent {
        isolated_agent: false,
        model: Some("gpt-test".into()),
        thinking_effort: ThinkingEffort::High,
        permission_level: PermissionLevel::Autonomous,
        skills: vec![],
        system_prompt: String::new(),
    };
    let origin = AgentOrigin::Lifecycle {
        operation_id: "bootstrap-home-race".into(),
    };
    let result = store
        .admit_agent(AgentAdmission {
            binding: None,
            created_by: None,
            owner: parent.owner.clone(),
            workspace_id: workspace.id.clone(),
            agent_id: AgentId::generate(),
            worktree_id: WorktreeId::generate(),
            profile: AgentProfileSnapshot {
                id: AgentProfileId::generate(),
                revision: 1,
                digest: content_digest(&content).unwrap(),
                content,
            },
            capabilities: RuntimeCapabilities::new([RuntimeCapability::Conversation]),
            title: None,
            first_message: None,
            creation_key: format!("lifecycle:{}", content_digest(&origin).unwrap()),
            origin,
            event_at: at,
        })
        .await
        .unwrap();
    let creation = result.creation();
    assert_eq!(creation.agent.status, AgentStatus::Starting);
    let startup = creation.agent.operation_lease().unwrap();
    assert_eq!(startup.op_kind, MajorOpKind::StartAgent);
    assert_eq!(startup.phase, OpExecPhase::Executing);
    assert_eq!(creation.agent.workspace_id, workspace.id);
    assert!(creation.agent.ready_at.is_none());
    assert_eq!(creation.worktree.status, WorktreeStatus::Creating);
    assert!(creation.worktree.base_commit.is_empty());
    let current = store.get_workspace(&workspace.id).await.unwrap().unwrap();
    assert_eq!(current.status, WorkspaceStatus::Preparing);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn native_home_receipt_survives_concurrent_early_agent_admission_without_reallocating() {
    let fixture =
        ColdFixture::open_for_route_and_origin(Vec::new(), None, None, Some("bootstrap-home-race"))
            .await;
    fixture.accept_managed_key().await;
    let pools = pools_with_store(Arc::new(fixture.mongo.store.clone()), &[]);
    pools.delay_claim_reply.store(true, Ordering::SeqCst);
    let worker = super::assignment::mongo_native_worker(
        &fixture,
        pools.clone(),
        &fixture.context.lease.owner_member,
        false,
    );
    let original_claim;
    let admission_at;
    {
        let mut create = Box::pin(fixture.execute(&worker));
        tokio::select! {
            result = &mut create => panic!("Create finished before the held Claim: {:?}", result.err()),
            result = tokio::time::timeout(Duration::from_secs(10), pools.entered.notified()) => {
                result.expect("fixture must have created and held the Claim");
            }
        }
        original_claim = pools.claim.lock().unwrap().clone().unwrap();
        let before = fixture.read().await;
        let reservation = before
            .lifecycle
            .home
            .as_ref()
            .unwrap()
            .native_pool
            .as_ref()
            .unwrap();
        assert!(reservation.claim.is_none());
        admission_at = rfc3339_at(SystemTime::now() + Duration::from_secs(1));
        admit_early_agent(&fixture, &before, admission_at.clone()).await;
        let admitted = fixture.read().await;
        assert!(admitted.revision > before.revision);
        assert_eq!(admitted.last_activity_at, admission_at);
        pools.resume.notify_one();
        create.await.unwrap();
    }
    let provisioned = fixture.read().await;
    assert_eq!(provisioned.status, SandboxStatus::Provisioning);
    assert_eq!(provisioned.operation_lease(), Some(&fixture.context.lease));
    assert_eq!(fixture.context.lease.op_kind, MajorOpKind::ProvisionSandbox);
    assert_eq!(fixture.context.lease.phase, OpExecPhase::Executing);
    let binding = provisioned.runtime.as_ref().unwrap();
    assert_eq!(binding.provision_generation, Some(1));
    assert!(binding.boot_id.is_some());
    assert!(!provisioned.credential.delivered);
    assert!(provisioned.work.lease.is_none());
    assert_eq!(provisioned.work.attempts, 0);
    assert_eq!(provisioned.last_activity_at, admission_at);
    let home = provisioned.lifecycle.home.unwrap();
    let claim = home.native_pool.unwrap().claim.unwrap();
    assert_eq!(pools.claim_creations.load(Ordering::SeqCst), 1);
    assert_eq!(claim.uid, original_claim.uid);
    assert_eq!(claim.request, original_claim.request);
    assert_eq!(home.receipt.unwrap().storage_generation, "pvc-uid");
    {
        let calls = pools.calls.lock().unwrap();
        assert_eq!(calls.iter().filter(|call| **call == "claim").count(), 1);
        assert_eq!(calls.iter().filter(|call| **call == "select").count(), 1);
        assert_eq!(calls.iter().filter(|call| **call == "adopt").count(), 1);
        assert!(!calls.contains(&"reclaim") && !calls.contains(&"cleanup"));
    }
    fixture.mongo.drop_database().await;
}

#[tokio::test]
async fn native_home_receipt_conflict_preserves_successor_lease_and_retirement() {
    for retiring in [false, true] {
        let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
        let created = harness.create().await;
        let pools = pools(&harness, &[]);
        pools.delay_claim_reply.store(true, Ordering::SeqCst);
        let (adapter, mut parent) =
            super::assignment::reserved_assignment(&harness, &created, pools.clone()).await;
        let store = harness.store.clone();
        let job = tokio::spawn(async move {
            super::assignment::save_assignment_claim(&store, &adapter, &mut parent).await
        });
        tokio::time::timeout(Duration::from_secs(2), pools.entered.notified())
            .await
            .unwrap();
        if retiring {
            harness
                .service
                .delete(
                    &caller("owner", [Capability::DeleteOwnSandbox]),
                    &created.id,
                )
                .await
                .unwrap();
        } else {
            let current = harness.stored(&created.id).await;
            harness
                .store
                .claim_sandbox_work(
                    &created.id,
                    "successor",
                    current.work.lease.unwrap().expires_at,
                    rfc3339_at(start_time(&created) + Duration::from_secs(7200)),
                )
                .await
                .unwrap()
                .unwrap();
        }
        let changed = harness.stored(&created.id).await;
        pools.resume.notify_one();
        assert_eq!(job.await.unwrap(), Err(SandboxStoreError::Conflict));
        assert_eq!(harness.stored(&created.id).await, changed);
        assert!(pools.claim.lock().unwrap().is_some());
        assert!(pools.disk.lock().unwrap().is_none());
        assert!(!pools.calls.lock().unwrap().contains(&"adopt"));
    }
}
