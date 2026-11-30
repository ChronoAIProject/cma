use super::controls::run_child_due;
use super::*;
use crate::sandbox::native_retirement_delivery::CaptureDelivery;
use layer2_core::sandbox::store::{AgentControlStore, AgentControlTarget, AgentStopRequest};
use layer2_core::sandbox::AgentStopReason;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn retirement_with_capture_stops_a_starting_agent_before_conversation_open() {
    starting_agent_before_conversation_open(false, OpenState::Unattempted).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn segmented_retirement_with_capture_stops_a_starting_agent_before_conversation_open() {
    starting_agent_before_conversation_open(true, OpenState::Unattempted).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn retirement_refuses_a_starting_agent_with_a_mismatched_open_digest() {
    starting_agent_before_conversation_open(false, OpenState::MismatchedDigest).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn workspace_removal_and_retirement_settle_after_a_lost_first_open_reply() {
    for segmented in [false, true] {
        starting_agent_before_conversation_open(segmented, OpenState::LostReply).await;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OpenState {
    Unattempted,
    MismatchedDigest,
    LostReply,
}

async fn starting_agent_before_conversation_open(segmented: bool, open: OpenState) {
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    use layer2_core::sandbox::store::WorktreeStore;
    use layer2_core::sandbox::store::{
        AgentAdmission, AgentAdmissionStore, AgentControlResult, AgentLogPublicationIdentity,
        AgentLogStore, AgentWorkMutation,
    };
    use layer2_core::sandbox::{AgentCleanupDebt, AgentLogKind, AgentOrigin, WorktreeStatus};
    use layer2_core::{Authorization, Capability, WorktreeId};
    use layer3_adapter::AgentProcessAction;
    use tower::ServiceExt;

    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let client = Client::with_uri_str(uri).await.unwrap();
    let name = format!("retirement_starting_{}", Uuid::new_v4().simple());
    let base = Arc::new(
        MongoSandboxStore::open(&client, &name)
            .await
            .unwrap()
            .with_segment_adoption_enabled(segmented),
    );
    let coordinator = OwnershipCoordinator::register(
        Arc::new(MongoAgentOwnership::open(&client, &name).await.unwrap()),
        member(),
    )
    .await
    .unwrap();
    let owned = Arc::new(
        (*base)
            .clone()
            .enable_agent_ownership("child-owner".into())
            .await
            .unwrap(),
    );
    let delivery = CaptureDelivery::new(owned.clone(), 1);
    let (fixture, mut parent, siblings, _) = active_siblings().await;
    let (transport, close_exchanges, server) = receiver().await;
    *fixture.backend.close_transport.lock().unwrap() = Some(transport);
    let template = &siblings[0];
    parent.revision = 1;
    base.create_sandbox(parent.clone()).await.unwrap();
    let mut workspace = fixture
        .harness
        .store
        .get_workspace(&template.workspace_id)
        .await
        .unwrap()
        .unwrap();
    workspace.revision = 1;
    workspace.profile.content.agent_profiles = vec![layer2_core::profiles::AgentProfileRef::new(
        template.profile.id.clone(),
        template.profile.revision,
    )];
    workspace.profile.digest =
        layer2_core::profiles::content_digest(&workspace.profile.content).unwrap();
    base.create_workspace(workspace.clone()).await.unwrap();
    let mut child_config =
        AgentWorkerConfig::new("child-owner", "test").with_ownership(Some(coordinator.clone()));
    child_config.retry_delay = Duration::from_secs(1);
    let child_worker =
        composed::configured_child_worker(&fixture, owned.clone(), delivery.clone(), child_config);
    let at = rfc3339_at(SystemTime::now());
    let admission = AgentAdmission {
        binding: None,
        created_by: None,
        owner: parent.owner.clone(),
        workspace_id: workspace.id.clone(),
        agent_id: layer2_core::AgentId::generate(),
        worktree_id: WorktreeId::generate(),
        profile: template.profile.clone(),
        capabilities: template.capabilities.clone(),
        title: None,
        first_message: None,
        origin: AgentOrigin::WorkspaceProfile { index: 0 },
        creation_key: format!("workspace-profile:{}:0", workspace.id),
        event_at: at.clone(),
    };
    let child = if segmented || open == OpenState::LostReply {
        base.admit_agent(admission)
            .await
            .unwrap()
            .creation()
            .agent
            .clone()
    } else {
        let creation = admission.materialize(&workspace).unwrap();
        let mut child = creation.agent;
        child.conversation.last_seq = 0;
        if open == OpenState::MismatchedDigest {
            child.work.cleanup_debt.push(AgentCleanupDebt {
                step: AgentWorkStep::OpenConversation,
                operation_id: AgentProcessAction::Open.operation_id(child.id.as_str(), 1),
                request_sha256: "a".repeat(64),
            });
        }
        base.create_worktree(creation.worktree).await.unwrap();
        base.create_agent(child.clone()).await.unwrap();
        child
    };
    assert_eq!(child.status, AgentStatus::Starting);
    assert_eq!(child.work.step, AgentWorkStep::AddWorktree);
    assert!(child.conversation.runtime_generation.is_none());
    assert!(child.work.receipts.is_empty());
    assert_eq!(
        child.work.cleanup_debt.is_empty(),
        open != OpenState::MismatchedDigest
    );
    assert!(!child.has_no_runtime_effects());
    if segmented {
        crate::store::skill_result_test_support::enable_segments(&base, &child).await;
        base.append_agent_log_keyed(
            &child.id,
            &AgentLogPublicationIdentity {
                key: "starting-stop-adoption".into(),
                fingerprint: [7; 32],
                appended_at: at.clone(),
            },
            AgentLogKind::AvailableCommandsSet {
                commands: Vec::new(),
            },
        )
        .await
        .unwrap();
    }

    let workspace_worker = if open == OpenState::LostReply {
        use crate::sandbox::workspace_worker::{
            WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies,
        };
        use layer2_core::sandbox::store::WorkspaceAdmissionStore as _;

        for _ in 0..2 {
            assert!(run_child_due(&child_worker, &child.id).await.unwrap());
        }
        let starting = owned.get_agent(&child.id).await.unwrap().unwrap();
        assert_eq!(starting.work.step, AgentWorkStep::OpenConversation);
        fixture
            .harness
            .backend
            .lose_next_response(WireOperation::OpenAgent);
        assert!(run_child_due(&child_worker, &child.id).await.unwrap());
        let uncertain = owned.get_agent(&child.id).await.unwrap().unwrap();
        assert_eq!(uncertain.status, AgentStatus::Starting);
        assert_eq!(uncertain.work.step, AgentWorkStep::OpenConversation);
        assert!(uncertain.conversation.conversation_id.is_none());
        assert!(uncertain.conversation.runtime_generation.is_none());
        let [debt] = &uncertain.work.cleanup_debt[..] else {
            panic!("expected exact durable initial Open debt");
        };
        assert_eq!(debt.step, AgentWorkStep::OpenConversation);
        assert!(fixture
            .backend
            .snapshot()
            .await
            .agents
            .values()
            .any(|launch| {
                launch.operation_id == debt.operation_id
                    && launch.request_sha256 == debt.request_sha256
            }));
        let now = SystemTime::now();
        let removing = base
            .begin_workspace_removal(&workspace.id, &workspace.owner, rfc3339_at(now))
            .await
            .unwrap();
        assert_eq!(
            removing.status,
            layer2_core::sandbox::WorkspaceStatus::Removing
        );
        let worker = WorkspaceWorker::new(
            WorkspaceWorkerDependencies {
                store: base.clone(),
                adapter: fixture.harness.adapter.clone(),
            },
            WorkspaceWorkerConfig::new("workspace-removal", "test"),
        );
        assert!(worker.run_one(&workspace.id, now).await.unwrap());
        let stopping = base.get_agent(&child.id).await.unwrap().unwrap();
        assert_eq!(stopping.requested_stop_reason, Some(AgentStopReason::Owner));
        assert_eq!(stopping.work.step, AgentWorkStep::FenceInteraction);
        // Observe the normal receipt-backed Close against the local Runtime fixture.
        *fixture.backend.close_transport.lock().unwrap() = None;
        fixture
            .harness
            .backend
            .lose_next_response(WireOperation::CloseAgent);
        Some(worker)
    } else {
        None
    };

    let mut parent = base.get_sandbox(&parent.id).await.unwrap().unwrap();
    let parent_revision = parent.revision;
    parent
        .begin_retirement(rfc3339_at(SystemTime::now()))
        .unwrap();
    base.save_sandbox(parent_revision, parent.clone())
        .await
        .unwrap();
    let parent_worker =
        composed::parent_worker(&fixture, base.clone(), "starting-parent", Some(&delivery));
    composed::run_due(&parent_worker, &parent.id).await;
    let pending = base.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(pending.work.step, SandboxWorkStep::StopAgents);
    assert_eq!(pending.runtime, parent.runtime);
    assert!(run_child_due(&child_worker, &child.id).await.unwrap());
    let closing = owned.get_agent(&child.id).await.unwrap().unwrap();
    assert_eq!(closing.status, AgentStatus::Starting);
    assert_eq!(closing.work.step, AgentWorkStep::CloseProcess);
    crate::store::skill_result_test_support::assert_format(&owned, &child.id, segmented).await;
    assert_eq!(
        closing.requested_stop_reason,
        Some(if workspace_worker.is_some() {
            AgentStopReason::Owner
        } else {
            AgentStopReason::SandboxRetired
        })
    );
    if let Some(workspace_worker) = workspace_worker {
        verify_workspace_retirement_overlap(
            &fixture,
            &base,
            &owned,
            &child_worker,
            &parent_worker,
            &workspace_worker,
            &closing,
        )
        .await;
        assert!(close_exchanges.lock().unwrap().is_empty());
        server.abort();
        delivery.tasks.drain(Duration::from_secs(1)).await.unwrap();
        client.database(&name).drop().await.unwrap();
        return;
    }

    assert_eq!(
        base.schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&closing),
            reason: AgentStopReason::Owner,
            requested_at: rfc3339_at(SystemTime::now()),
        })
        .await
        .unwrap(),
        AgentControlResult::Existing(closing.clone()),
    );
    let routes = crate::projections::AgentProjectionServices::new(
        layer1_public::agent_page::AgentPageOrigin::new("https://cma.example").unwrap(),
        base.clone(),
        Arc::new(layer2_core::profiles::store::InMemoryProfileStore::default()),
        Arc::new(LiveAgentRegistry::default()),
        Arc::new(crate::projections::UnavailableSandboxResources),
        template.capabilities.clone(),
    )
    .router(Arc::new(
        crate::store::MongoOperationStore::open_for_test(&client, &name)
            .await
            .unwrap(),
    ));
    let mut request = Request::post(format!("/api/v1/agents/{}/stop", child.id))
        .header("Idempotency-Key", "owner-stop-during-retirement")
        .header("Content-Type", "application/json")
        .body(Body::from(r#"{"reason":"owner"}"#))
        .unwrap();
    request
        .extensions_mut()
        .insert(layer1_public::AuthenticatedSubject(parent.owner.clone()));
    request
        .extensions_mut()
        .insert(Authorization::new([Capability::UseOwnSandboxes]));
    let response = routes.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    assert_eq!(
        owned.get_agent(&child.id).await.unwrap(),
        Some(closing.clone())
    );

    let close_result = run_child_due(&child_worker, &child.id).await;
    let after_close = owned.get_agent(&child.id).await.unwrap().unwrap();
    if open == OpenState::MismatchedDigest {
        assert_eq!(after_close.work.step, AgentWorkStep::CloseProcess);
        assert_eq!(after_close.work.cleanup_debt, closing.work.cleanup_debt);
        assert!(after_close.work.receipts.is_empty());
        assert_eq!(
            base.get_sandbox(&parent.id)
                .await
                .unwrap()
                .unwrap()
                .work
                .step,
            SandboxWorkStep::StopAgents
        );
        assert!(close_exchanges.lock().unwrap().is_empty());
        server.abort();
        delivery.tasks.drain(Duration::from_secs(1)).await.unwrap();
        client.database(&name).drop().await.unwrap();
        return;
    }
    assert!(close_result.unwrap());
    let last_event = owned.agent_log(&child.id, 0, 10).await.unwrap().pop();
    assert_eq!(
        after_close.work.step,
        AgentWorkStep::PublishStopped,
        "last Agent event: {last_event:?}"
    );
    assert!(after_close.work.receipts.is_empty());
    let authority = coordinator.acquire(&child.id).await.unwrap().unwrap();
    let stale = AgentWorkMutation {
        expected_agent_revision: after_close.revision - 1,
        holder: "child-owner".into(),
        fence: closing.work.next_fence,
        agent: after_close.clone(),
        worktree: None,
        appended_at: after_close.updated_at.clone(),
        sandbox_event: None,
        agent_logs: vec![AgentLogKind::WorkStepCompleted {
            step: AgentWorkStep::CloseProcess,
        }],
    };
    assert_eq!(
        authority.run(owned.commit_agent_work(stale)).await.unwrap(),
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(owned.get_agent(&child.id).await.unwrap(), Some(after_close));
    assert!(close_exchanges.lock().unwrap().is_empty());
    assert!(!fixture
        .backend
        .calls
        .snapshot()
        .contains(&"receiver-close-attempt".into()));
    assert!(run_child_due(&child_worker, &child.id).await.unwrap());
    let stopped = owned.get_agent(&child.id).await.unwrap().unwrap();
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert_eq!(stopped.stop_reason, Some(AgentStopReason::SandboxRetired));
    let stopped_worktree = base
        .get_worktree(&child.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stopped_worktree.status, WorktreeStatus::Failed);
    for _ in 0..8 {
        if base.get_sandbox(&parent.id).await.unwrap().unwrap().status == SandboxStatus::Retired {
            break;
        }
        composed::run_due(&parent_worker, &parent.id).await;
    }
    let retired = base.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(retired.status, SandboxStatus::Retired);
    assert!(retired.runtime.is_none());
    server.abort();
    delivery.tasks.drain(Duration::from_secs(1)).await.unwrap();
    client.database(&name).drop().await.unwrap();
}

async fn verify_workspace_retirement_overlap(
    fixture: &super::super::super::Fixture,
    base: &MongoSandboxStore,
    owned: &MongoSandboxStore,
    child_worker: &AgentWorker,
    parent_worker: &SandboxWorker,
    workspace_worker: &crate::sandbox::workspace_worker::WorkspaceWorker,
    closing: &Agent,
) {
    use layer2_core::sandbox::store::WorktreeStore;
    use layer2_core::sandbox::{WorkspaceStatus, WorktreeStatus};
    use layer3_adapter::wire::RequestFrame;

    let close_request = closing.close_process_request().unwrap();
    assert!(run_child_due(child_worker, &closing.id).await.unwrap());
    let uncertain = owned.get_agent(&closing.id).await.unwrap().unwrap();
    assert_eq!(uncertain.status, AgentStatus::Starting);
    assert_eq!(uncertain.work.step, AgentWorkStep::CloseProcess);
    assert_eq!(uncertain.work.cleanup_debt, closing.work.cleanup_debt);
    assert_eq!(
        uncertain.requested_stop_reason,
        Some(AgentStopReason::Owner)
    );

    assert!(run_child_due(child_worker, &closing.id).await.unwrap());
    let confirmed = owned.get_agent(&closing.id).await.unwrap().unwrap();
    assert_eq!(confirmed.work.step, AgentWorkStep::PublishStopped);
    assert!(confirmed.work.cleanup_debt.is_empty());
    assert!(confirmed.work.receipts.iter().any(|receipt| {
        receipt.step == AgentWorkStep::CloseProcess
            && receipt.operation_id == close_request.operation_id
            && receipt.request_sha256 == close_request.request_sha256
    }));
    let requests = fixture.harness.backend.requests().await;
    let attempts = requests
        .iter()
        .filter_map(|(_, request)| match request {
            RequestFrame::CloseAgent(frame) if frame.request.agent_id == close_request.agent_id => {
                assert_eq!(frame.request, close_request);
                Some(frame.authority_fence)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(attempts.len(), 2);
    assert!(attempts[1] > attempts[0]);

    assert!(run_child_due(child_worker, &closing.id).await.unwrap());
    let stopped = owned.get_agent(&closing.id).await.unwrap().unwrap();
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert_eq!(stopped.stop_reason, Some(AgentStopReason::Owner));
    let worktree = base
        .get_worktree(&closing.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(worktree.status, WorktreeStatus::Failed);
    for _ in 0..8 {
        if base
            .get_sandbox(&closing.sandbox_id)
            .await
            .unwrap()
            .unwrap()
            .status
            == SandboxStatus::Retired
        {
            break;
        }
        composed::run_due(parent_worker, &closing.sandbox_id).await;
    }
    let sandbox = base
        .get_sandbox(&closing.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(sandbox.status, SandboxStatus::Retired);
    assert!(sandbox.runtime.is_none());

    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let now = SystemTime::now();
            workspace_worker
                .run_one(&closing.workspace_id, now)
                .await
                .unwrap();
            child_worker.run_one(&closing.id, now).await.unwrap();
            let workspace = base
                .get_workspace(&closing.workspace_id)
                .await
                .unwrap()
                .unwrap();
            if workspace.status == WorkspaceStatus::Removed {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("Workspace removal settles after its Agent and Sandbox");
    let deleted = owned.get_agent(&closing.id).await.unwrap().unwrap();
    assert_eq!(deleted.status, AgentStatus::Deleted);
    assert_eq!(deleted.stop_reason, Some(AgentStopReason::Owner));
    let worktree = base
        .get_worktree(&closing.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(worktree.status, WorktreeStatus::Removed);
}
