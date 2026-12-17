use super::*;
use crate::sandbox::workspace_worker::{
    WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies,
};
use layer2_core::sandbox::store::{
    SandboxStoreError, WorkspaceAdmissionStore as _, WorkspaceLifecycleStore,
};
use layer2_core::sandbox::SandboxEventKind;
use layer3_adapter::wire::v4::{
    CommandPlan, InitializeWorkspacePayload, InitializeWorkspaceRequest, MutationProvenance,
    RuntimeIdentity, StopAgentPayload, StopAgentRequest, WorkspacePlan,
};

mod cascade_regression_tests;
mod owner_header_tests;
mod settlement_fixture;
mod settlement_tests;

fn workspace_worker<S: FixtureStore + WorkspaceLifecycleStore>(
    harness: &Harness<S>,
) -> Arc<WorkspaceWorker> {
    WorkspaceWorker::new(
        WorkspaceWorkerDependencies {
            store: harness.store.clone(),
            adapter: harness.adapter.clone(),
        },
        WorkspaceWorkerConfig::new("workspace-removal", DEPLOYMENT_ID),
    )
}

#[tokio::test]
async fn workspace_worker_finishes_in_memory_creation_and_removal() {
    let harness = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    let now = SystemTime::now();
    let at = rfc3339_at(now);
    let target = preparing_workspace(&harness, "memory-worker", &at);
    harness
        .store
        .create_workspace(target.clone())
        .await
        .unwrap();

    let worker = workspace_worker(&harness);
    assert!(worker.run_one(&target.id, now).await.unwrap());
    let ready = harness
        .store
        .get_workspace(&target.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ready.status, WorkspaceStatus::Ready);
    assert!(ready.resolved_commit.is_some());
    let removing = harness
        .store
        .begin_workspace_removal(&target.id, &target.owner, at)
        .await
        .unwrap();
    assert_eq!(removing.status, WorkspaceStatus::Removing);
    assert!(worker.run_one(&target.id, now).await.unwrap());
    assert!(!worker.run_one(&target.id, now).await.unwrap());
    let removed = harness
        .store
        .get_workspace(&target.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(removed.status, WorkspaceStatus::Removed);
    let runtime = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert!(!runtime.workspaces.contains_key(&target.name));
    assert!(runtime.workspaces.contains_key(&harness.workspace.name));
    let events = harness
        .store
        .sandbox_events(&target.sandbox_id, 0, 50)
        .await
        .unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(&event.kind,
                SandboxEventKind::WorkspaceRemoved { workspace_id } if workspace_id == &target.id
            ))
            .count(),
        1
    );
}

#[tokio::test]
async fn workspace_worker_refuses_stale_in_memory_custody_after_takeover() {
    use layer2_core::sandbox::store::WorkspaceWorkerStore;

    let harness = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    let now = SystemTime::now();
    let at = rfc3339_at(now);
    let target = preparing_workspace(&harness, "memory-takeover", &at);
    harness
        .store
        .create_workspace(target.clone())
        .await
        .unwrap();
    let expiry = rfc3339_at(now + Duration::from_secs(5));
    let first = harness
        .store
        .claim_workspace_work(&target.id, "first", at.clone(), expiry.clone())
        .await
        .unwrap()
        .unwrap();
    let (lease, originating_fence) = harness.store.workspace_operation(&first).await.unwrap();
    let parent = harness
        .store
        .get_sandbox(&target.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    harness
        .store
        .pin_workspace_effect_target(&first, &lease, &parent, &[])
        .await
        .unwrap();
    assert!(harness
        .store
        .claim_workspace_work(&target.id, "second", at, expiry.clone())
        .await
        .unwrap()
        .is_none());

    let second = harness
        .store
        .claim_workspace_work(
            &target.id,
            "second",
            expiry,
            rfc3339_at(now + Duration::from_secs(10)),
        )
        .await
        .unwrap()
        .unwrap();
    let (current, origin_after_takeover) =
        harness.store.workspace_operation(&second).await.unwrap();
    assert_eq!(current.op_id, lease.op_id);
    assert_eq!(current.deadline_at_ms, lease.deadline_at_ms);
    assert!(current.op_fence > lease.op_fence);
    assert_eq!(origin_after_takeover, originating_fence);
    let mut changed = second.clone();
    changed.path = "/home/cma/different-workspace".into();
    assert!(matches!(
        harness
            .store
            .pin_workspace_effect_target(&changed, &current, &parent, &[])
            .await,
        Err(SandboxStoreError::Conflict)
    ));
    assert!(matches!(
        harness
            .store
            .pin_workspace_effect_target(&first, &lease, &parent, &[])
            .await,
        Err(SandboxStoreError::Conflict)
    ));
    harness
        .store
        .pin_workspace_effect_target(&second, &current, &parent, &[])
        .await
        .unwrap();
}

#[tokio::test]
async fn workspace_worker_settles_in_memory_removal_after_pause() {
    let harness = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    let now = SystemTime::now();
    let target = &harness.workspace;
    let removing = harness
        .store
        .begin_workspace_removal(&target.id, &target.owner, rfc3339_at(now))
        .await
        .unwrap();
    assert_eq!(removing.status, WorkspaceStatus::Removing);
    let paused = cascade_regression_tests::guarded_pause(&harness, now).await;

    let request_count = harness.backend.requests().await.len();
    assert!(workspace_worker(&harness)
        .run_one(&target.id, now)
        .await
        .unwrap());
    let removed = harness
        .store
        .get_workspace(&target.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(removed.status, WorkspaceStatus::Removed);
    assert_eq!(harness.backend.requests().await.len(), request_count);
    assert_eq!(
        harness
            .store
            .pending_workspace_removal_paths(&paused)
            .unwrap(),
        vec![(target.id.to_string(), target.path.clone())]
    );
    let runtime = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert!(runtime.workspaces.contains_key(&target.name));
    assert_eq!(
        harness.store.get_sandbox(&target.sandbox_id).await.unwrap(),
        Some(paused)
    );
}

fn preparing_workspace(harness: &Harness, name: &str, at: &str) -> Workspace {
    let mut workspace = harness.workspace.clone();
    workspace.id = WorkspaceId::generate();
    workspace.name = name.into();
    workspace.path = format!("/home/cma/{name}");
    workspace.profile.content.name = name.into();
    workspace.profile.content.location = WorkspaceLocation::Directory { name: name.into() };
    workspace.status = WorkspaceStatus::Preparing;
    workspace.ready_at = None;
    workspace.resolved_commit = None;
    workspace.work = WorkspaceWorkState::new(at.into());
    workspace
}

#[tokio::test]
async fn workspace_removal_survives_worker_recreation_and_ambiguous_child_stop() {
    use super::startup_scheduling_tests::{claim_memory_startup, memory_startup_receipt};

    let harness = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    let first = harness.admit("first", Vec::new()).await;
    let second = harness.admit("second", Vec::new()).await;
    for agent in [&first, &second] {
        let claim = claim_memory_startup(&harness, agent).await;
        let receipt = memory_startup_receipt(&harness, &claim).await;
        harness
            .store
            .publish_startup_ready(&claim, &receipt, &rfc3339_at(SystemTime::now()))
            .await
            .unwrap();
    }
    let first = harness.stored(&first.id).await;
    let second = harness.stored(&second.id).await;
    assert_eq!(first.status, AgentStatus::Ready);
    assert_eq!(second.status, AgentStatus::Ready);
    let now = SystemTime::now();
    let at = rfc3339_at(now);
    let workspace = &harness.workspace;
    let store = &harness.store;
    let admit = || store.begin_workspace_removal(&workspace.id, &workspace.owner, at.clone());
    let removing = admit().await.unwrap();
    assert_eq!(removing.status, WorkspaceStatus::Removing);
    assert_eq!(admit().await.unwrap(), removing);

    let removals = Arc::new(Mutex::new(Vec::new()));
    let worker = || {
        WorkspaceWorker::new_recording_removals(
            WorkspaceWorkerDependencies {
                store: store.clone(),
                adapter: harness.adapter.clone(),
            },
            WorkspaceWorkerConfig::new("workspace-removal", DEPLOYMENT_ID),
            removals.clone(),
        )
    };
    let observed = harness
        .adapter
        .runtime_status(&harness.runtime)
        .await
        .unwrap();
    for (mut agent, reason) in [
        (first, AgentStopReason::Operator),
        (second, AgentStopReason::Owner),
    ] {
        let fence = agent.operation_fence().max(agent.work.next_fence) + 1;
        let rt_op_id =
            layer2_core::DeterministicKeyTree::new(agent.id.as_str(), "fixture-stop", fence)
                .supervisor_operation_key("stop_agent")
                .to_string();
        let request = StopAgentRequest::new_v4(
            fence,
            StopAgentPayload {
                rt_op_id,
                slot: layer3_adapter::AgentSlot::new(agent.id.as_str()),
            },
            MutationProvenance {
                originating_fence: fence,
                runtime: RuntimeIdentity {
                    sandbox_id: observed.sandbox_id.clone(),
                    generation: observed.generation,
                    home_identity: observed.home_identity.clone(),
                    boot_id: observed.boot_id.clone(),
                },
                workspace_id: Some(workspace.id.to_string()),
            },
        );
        harness
            .backend
            .lose_next_lifecycle_response(&harness.runtime, &request.request.rt_op_id);
        assert!(matches!(
            harness.adapter.stop_agent(&harness.runtime, &request).await,
            Err(AdapterError::Unavailable(_))
        ));
        assert_eq!(harness.stored(&agent.id).await, agent);
        assert!(removals.lock().unwrap().is_empty());
        let stopped = harness
            .adapter
            .stop_agent(&harness.runtime, &request)
            .await
            .unwrap();
        assert_eq!(stopped.authority_fence, fence);
        assert_eq!(stopped.receipt.rt_op_id, request.request.rt_op_id);
        assert_eq!(stopped.receipt.slot, request.request.slot);
        assert_eq!(stopped.receipt.live_processes, 0);

        // Publish terminal child fixtures after the matching Stop was observed.
        let revision = agent.revision;
        agent
            .transition(AgentStatus::Stopped, at.clone(), Some(reason))
            .unwrap();
        agent.work.settle(at.clone());
        store.save_agent(revision, agent.clone()).await.unwrap();
        store
            .schedule_agent_delete(AgentDeleteRequest {
                target: AgentControlTarget::from(&agent),
                requested_at: at.clone(),
            })
            .await
            .unwrap();
        settlement_fixture::settle_memory_removal_control(&harness, &agent.id).await;
    }
    assert!(worker().run_one(&workspace.id, now).await.unwrap());
    assert!(!worker().run_one(&workspace.id, now).await.unwrap());
    assert_eq!(admit().await.unwrap().status, WorkspaceStatus::Removed);
    assert_eq!(removals.lock().unwrap().len(), 1);
    assert_eq!(harness.adapter.runtime_inventory().await.unwrap().len(), 1);
}

#[tokio::test]
async fn removing_workspace_fences_new_agent_admission_without_requiring_an_owner_stop() {
    let harness = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    let agent = harness.admit("starting", Vec::new()).await;
    assert_workspace_child_removal(&harness, &agent).await;
}

async fn assert_workspace_child_removal(harness: &Harness, agent: &Agent) {
    harness
        .store
        .begin_workspace_removal(
            &harness.workspace.id,
            &harness.workspace.owner,
            rfc3339_at(SystemTime::now()),
        )
        .await
        .unwrap();
    settlement_fixture::assert_new_child_refused(harness, agent).await;
    let config = WorkspaceWorkerConfig::new("workspace-cascade", DEPLOYMENT_ID);
    let step = config.custody_retry_delay;
    assert!(step < config.retry_delay);
    let now = SystemTime::now();
    let worker = WorkspaceWorker::new(
        WorkspaceWorkerDependencies {
            store: harness.store.clone(),
            adapter: harness.adapter.clone(),
        },
        config,
    );
    let id = &harness.workspace.id;
    let assert_waiting = async |ready_at| {
        let pending = harness.store.get_workspace(id).await.unwrap().unwrap();
        assert_eq!(pending.status, WorkspaceStatus::Removing);
        assert!(pending.work.lease.is_none());
        assert_eq!(pending.work.ready_at, rfc3339_at(ready_at));
    };
    assert!(worker.run_one(id, now).await.unwrap());
    assert_waiting(now + step).await;
    assert!(!worker.run_one(id, now).await.unwrap());
    assert_eq!(
        harness.stored(&agent.id).await.requested_stop_reason,
        Some(AgentStopReason::Owner)
    );
    settlement_fixture::settle_memory_removal_control(harness, &agent.id).await;
    assert_eq!(harness.stored(&agent.id).await.status, AgentStatus::Stopped);
    assert!(worker.run_one(id, now + step).await.unwrap());
    assert_waiting(now + step * 2).await;
    assert_eq!(
        harness.stored(&agent.id).await.status,
        AgentStatus::Deleting
    );
    settlement_fixture::settle_memory_removal_control(harness, &agent.id).await;
    assert!(worker.run_one(id, now + step * 2).await.unwrap());
    assert_eq!(harness.stored(&agent.id).await.status, AgentStatus::Deleted);
    assert_eq!(
        harness
            .store
            .get_workspace(&harness.workspace.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorkspaceStatus::Removed
    );
}

#[tokio::test]
async fn workspace_removal_rejects_foreign_owner_and_does_not_stop_agents_elsewhere() {
    let harness = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    let agent = settlement_fixture::admit_ready_agent(&harness, "retained").await;
    assert_eq!(
        harness
            .store
            .begin_workspace_removal(
                &harness.workspace.id,
                &SubjectId::new("other-owner"),
                rfc3339_at(harness.now)
            )
            .await,
        Err(SandboxStoreError::NotFound)
    );
    let mut empty = harness.workspace.clone();
    empty.id = WorkspaceId::generate();
    empty.name = "empty".into();
    empty.path = "/home/cma/empty".into();
    empty.profile.content.name = "empty".into();
    empty.profile.content.location = WorkspaceLocation::Directory {
        name: "empty".into(),
    };
    let status = harness
        .adapter
        .runtime_status(&harness.runtime)
        .await
        .unwrap();
    let operation = layer2_core::DeterministicKeyTree::new(empty.id.as_str(), "fixture-create", 1)
        .supervisor_operation_key("initialize-workspace");
    let receipt = harness
        .adapter
        .initialize_workspace(
            &harness.runtime,
            &InitializeWorkspaceRequest::new_v4(
                1,
                InitializeWorkspacePayload {
                    rt_op_id: operation.to_string(),
                    workspace: WorkspacePlan {
                        workspace_id: empty.id.to_string(),
                        name: empty.name.clone(),
                        source: AdapterWorkspaceSource::Init,
                        clone_depth: 1,
                        repository_connection_id: None,
                    },
                    setup: CommandPlan {
                        commands: Vec::new(),
                        timeout_seconds: 10,
                        total_timeout_seconds: 10,
                        output_limit_bytes: 1024,
                    },
                },
                MutationProvenance {
                    originating_fence: 1,
                    runtime: RuntimeIdentity {
                        sandbox_id: status.sandbox_id,
                        generation: status.generation,
                        home_identity: status.home_identity,
                        boot_id: status.boot_id,
                    },
                    workspace_id: None,
                },
            ),
        )
        .await
        .unwrap()
        .receipt
        .workspace;
    empty.resolved_commit = Some(receipt.resolved_commit);
    harness.store.create_workspace(empty.clone()).await.unwrap();
    let now = SystemTime::now();
    harness
        .store
        .begin_workspace_removal(&empty.id, &empty.owner, rfc3339_at(now))
        .await
        .unwrap();
    assert!(workspace_worker(&harness)
        .run_one(&empty.id, now)
        .await
        .unwrap());
    assert_eq!(
        harness
            .store
            .get_workspace(&empty.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorkspaceStatus::Removed
    );
    assert_eq!(harness.stored(&agent.id).await.status, AgentStatus::Ready);
    assert_eq!(harness.stored(&agent.id).await.requested_stop_reason, None);
}
