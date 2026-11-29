use super::controls::run_child_due;
use super::*;
use crate::sandbox::native_retirement_delivery::CaptureDelivery;
use layer2_core::sandbox::store::{AgentControlStore, AgentControlTarget, AgentStopRequest};
use layer2_core::sandbox::AgentStopReason;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn retirement_with_capture_stops_a_starting_agent_before_conversation_open() {
    starting_agent_before_conversation_open(false, false).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn segmented_retirement_with_capture_stops_a_starting_agent_before_conversation_open() {
    starting_agent_before_conversation_open(true, false).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn retirement_keeps_starting_agent_with_unsettled_open_debt() {
    starting_agent_before_conversation_open(false, true).await;
}

async fn starting_agent_before_conversation_open(segmented: bool, open_debt: bool) {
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
    let child = if segmented {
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
        if open_debt {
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
    assert_eq!(child.work.cleanup_debt.is_empty(), !open_debt);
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

    let mut parent = base.get_sandbox(&parent.id).await.unwrap().unwrap();
    let parent_revision = parent.revision;
    parent.begin_retirement(at).unwrap();
    base.save_sandbox(parent_revision, parent.clone())
        .await
        .unwrap();
    let parent_worker =
        composed::parent_worker(&fixture, base.clone(), "starting-parent", Some(&delivery));
    composed::run_due(&parent_worker, &parent.id).await;
    let pending = base.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(pending.work.step, SandboxWorkStep::StopAgents);
    assert_eq!(pending.runtime, parent.runtime);
    let child_worker = composed::child_worker(
        &fixture,
        owned.clone(),
        coordinator.clone(),
        delivery.clone(),
    );
    assert!(run_child_due(&child_worker, &child.id).await.unwrap());
    let closing = owned.get_agent(&child.id).await.unwrap().unwrap();
    assert_eq!(closing.status, AgentStatus::Starting);
    assert_eq!(closing.work.step, AgentWorkStep::CloseProcess);
    crate::store::skill_result_test_support::assert_format(&owned, &child.id, segmented).await;
    assert_eq!(
        closing.requested_stop_reason,
        Some(AgentStopReason::SandboxRetired)
    );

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
    if open_debt {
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
