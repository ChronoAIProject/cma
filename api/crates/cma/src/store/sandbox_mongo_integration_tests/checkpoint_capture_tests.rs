use crate::store::sandbox_mongo_integration_tests::work_lease_deadline;
use layer2_core::sandbox::store::{
    SandboxLifecycleAgentScope, SandboxLifecycleExecutionStore, SandboxLifecycleMutation,
    SandboxMutationGuard,
};

use super::*;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};

use crate::store::sandbox_maintenance::mongo_integration_tests::{
    active_sandbox, insert_agent, ready_agent,
};

mod concurrency_tests;
mod cooldown_tests;
mod identity_receipt_tests;
mod publication_tests;
mod quiet_tests;
mod renewal_tests;
mod writer_retry_tests;

const QUIET_AT: &str = "2026-09-04T23:58:00Z";

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retained_pause_waits_for_missing_pinned_agents_in_the_same_transaction() {
    use axum::{
        body::{to_bytes, Body},
        http::{Method, Request, StatusCode},
    };
    use layer1_public::{
        rest::{hierarchy_router, HierarchyState},
        AuthenticatedSubject,
    };
    use layer2_core::profiles::store::InMemoryProfileStore;
    use layer2_core::sandbox::store::{SandboxLifecycleCommand, SandboxLifecycleCommandStore};
    use layer2_core::sandbox::{
        FixedSandboxCredentialPrerequisite, HierarchyReadService, SandboxPolicy, SandboxService,
    };
    use tower::ServiceExt as _;

    let (client, name) = database("pause_profile_priority").await;
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    store.install_sandbox_admission_routing_fixture().unwrap();
    let parent = MongoSandboxStore::retained_pause_fixture_sandbox();
    store.create_sandbox(parent.clone()).await.unwrap();
    let mut agent = ready_agent(&parent, "agt_pause_profile_priority");
    let mut workspace = ready_workspace(&parent, agent.workspace_id.as_str(), "project");
    workspace
        .profile
        .content
        .agent_profiles
        .push(layer2_core::profiles::AgentProfileRef {
            id: agent.profile.id.clone(),
            revision: agent.profile.revision,
        });
    workspace.profile.digest =
        layer2_core::profiles::content_digest(&workspace.profile.content).unwrap();
    agent.origin = AgentOrigin::WorkspaceProfile { index: 0 };
    agent.creation_key = format!("workspace-profile:{}:0", workspace.id);
    store.create_workspace(workspace.clone()).await.unwrap();

    let profiles = Arc::new(InMemoryProfileStore::default());
    let operations = crate::store::operation::MongoOperationStore::open(&client, &name)
        .await
        .unwrap();
    let app = hierarchy_router(HierarchyState::new(
        SandboxService::new(
            store.clone(),
            profiles.clone(),
            SandboxPolicy::default(),
            Arc::new(FixedSandboxCredentialPrerequisite::Ready),
        ),
        WorkspaceService::new(store.clone(), profiles),
        HierarchyReadService::new(store.clone()),
        Arc::new(operations),
    ));
    let pause = |key: &str| {
        let mut request = Request::builder()
            .method(Method::POST)
            .uri(format!("/api/v1/sandboxes/{}/pause", parent.id))
            .header("Idempotency-Key", key)
            .body(Body::empty())
            .unwrap();
        request
            .extensions_mut()
            .insert(AuthenticatedSubject(parent.owner.clone()));
        request
            .extensions_mut()
            .insert(Authorization::new([Capability::UseOwnSandboxes]));
        app.clone().oneshot(request)
    };
    let refused = pause("pause-missing-profile-agent").await.unwrap();
    assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body: serde_json::Value =
        serde_json::from_slice(&to_bytes(refused.into_body(), 65536).await.unwrap()).unwrap();
    assert_eq!(body["code"], "sandbox_lifecycle_unavailable");
    let command = SandboxLifecycleCommand::pause(
        parent.id.clone(),
        parent.owner.clone(),
        layer2_core::now_rfc3339(),
        None,
    )
    .at_revision(parent.revision);
    assert_eq!(
        store.schedule_sandbox_lifecycle(command).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store.get_sandbox(&parent.id).await.unwrap(),
        Some(parent.clone())
    );
    assert_eq!(
        store.get_workspace(&workspace.id).await.unwrap(),
        Some(workspace)
    );
    assert!(store.get_agent(&agent.id).await.unwrap().is_none());
    assert!(store
        .sandbox_events(&parent.id, 0, 10)
        .await
        .unwrap()
        .is_empty());

    insert_agent(&store, &agent, QUIET_AT).await;
    let accepted = pause("pause-with-profile-agent").await.unwrap();
    assert_eq!(accepted.status(), StatusCode::ACCEPTED);
    let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
    let pausing = reopened.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(pausing.status, SandboxStatus::Pausing);
    assert_eq!(pausing.revision, parent.revision + 1);
    let lease = pausing.in_flight_operation().unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::PauseSandbox);
    assert_eq!(lease.op_fence, 1);
    let stored = reopened
        .sandboxes
        .find_one(doc! {"_id": parent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let persisted_lease: ActiveOpLease =
        mongodb::bson::deserialize_from_document(stored.get_document("op_lease").unwrap().clone())
            .unwrap();
    assert_eq!(&persisted_lease, lease);
    super::sandbox_lifecycle_tests::assert_parked_cohort(&reopened, &[agent], lease).await;
    let events = reopened.sandbox_events(&parent.id, 0, 10).await.unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(
        events[0].kind,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Active,
            to: SandboxStatus::Pausing,
        }
    );
    let replay = pause("pause-with-profile-agent").await.unwrap();
    assert_eq!(replay.status(), StatusCode::ACCEPTED);
    assert_eq!(
        reopened.get_sandbox(&parent.id).await.unwrap(),
        Some(pausing)
    );
    assert_eq!(
        reopened.sandbox_events(&parent.id, 0, 10).await.unwrap(),
        events
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn runtime_writer_claims_require_persisted_parent_authority() {
    let (client, name) = database("writer_missing_parent").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let parent = active_sandbox("sbx_missing_writer_parent");
    let agent = ready_agent(&parent, "agt_missing_writer_parent");
    insert_agent(&store, &agent, NOW).await;
    let agent = schedule_stop_writer(&store, agent, None).await;
    let workspace = workspace(&parent, agent.workspace_id.as_str(), "project");
    store.create_workspace(workspace.clone()).await.unwrap();
    assert_eq!(
        store
            .claim_agent_work(&agent.id, "writer", NOW.into(), MINUTE.into())
            .await,
        Err(SandboxStoreError::NotFound)
    );
    assert_eq!(
        store
            .claim_workspace_work(&workspace.id, "writer", NOW.into(), work_lease_deadline())
            .await,
        Err(SandboxStoreError::NotFound)
    );
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));
    assert_eq!(
        store.get_workspace(&workspace.id).await.unwrap(),
        Some(workspace)
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn checkpoint_capture_begin_requires_every_agent_log_to_match_its_head() {
    let (client, name) = database("capture_log_integrity").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    for missing in [true, false] {
        let (parent, _, agent) = capture_fixture(&store, &format!("log_{missing}")).await;
        if missing {
            store
                .agent_log
                .delete_one(doc! { "agent_id": agent.id.as_str(), "seq": 1_i64 })
                .await
                .unwrap();
        } else {
            let entry = AgentLogEntry {
                agent_id: agent.id.clone(),
                seq: 2,
                appended_at: NOW.into(),
                kind: AgentLogKind::ConversationOpened {
                    conversation_id: agent.conversation.conversation_id.clone().unwrap(),
                    runtime_generation: 1,
                },
            };
            store
                .agent_log
                .insert_one(crate::store::agent_log::log_document(&entry).unwrap())
                .await
                .unwrap();
        }
        assert_eq!(
            store.commit_sandbox_lifecycle(begin(&parent)).await,
            Err(SandboxStoreError::SequenceConflict)
        );
        assert_eq!(
            store.get_sandbox(&parent.id).await.unwrap(),
            Some(parent.clone())
        );
        assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));
        assert!(store
            .sandbox_events(&parent.id, 0, 10)
            .await
            .unwrap()
            .is_empty());
    }
    client.database(&name).drop().await.unwrap();
}

async fn capture_fixture(store: &MongoSandboxStore, suffix: &str) -> (Sandbox, Workspace, Agent) {
    let mut parent = active_sandbox(&format!("sbx_capture_{suffix}"));
    parent.work = SandboxWorkState::settled(NOW.into());
    store.create_sandbox(parent.clone()).await.unwrap();
    let agent = ready_agent(&parent, &format!("agt_capture_{suffix}"));
    let workspace = ready_workspace(&parent, agent.workspace_id.as_str(), "project");
    store.create_workspace(workspace.clone()).await.unwrap();
    insert_agent(store, &agent, QUIET_AT).await;
    (parent, workspace, agent)
}

async fn schedule_stop_writer(
    store: &MongoSandboxStore,
    mut agent: Agent,
    expiry: Option<&str>,
) -> Agent {
    agent
        .request_stop(AgentStopReason::Owner, NOW.into())
        .unwrap();
    agent.work.ready_at = NOW.into();
    let mut lease = ActiveOpLease::successor(
        agent.operation_lease(),
        format!("capture-stop-{}", agent.id),
        MajorOpKind::StopAgent,
        if expiry.is_some() {
            "old"
        } else {
            crate::store::agent_control_transaction::CONTROL_UNCLAIMED
        }
        .into(),
        mongodb::bson::DateTime::parse_rfc3339_str(NOW)
            .unwrap()
            .timestamp_millis(),
    )
    .unwrap();
    lease.lease_until_ms = expiry.map_or(0, |expiry| {
        mongodb::bson::DateTime::parse_rfc3339_str(expiry)
            .unwrap()
            .timestamp_millis()
    });
    agent.hydrate_operation_lease(Some(lease.clone()));
    let mut fields = agent_replacement_fields(&agent).unwrap();
    fields.insert(
        "op_lease",
        mongodb::bson::serialize_to_document(&lease).unwrap(),
    );
    assert_eq!(
        store
            .agents
            .update_one(doc! {"_id": agent.id.as_str()}, doc! {"$set": fields})
            .await
            .unwrap()
            .matched_count,
        1
    );
    assert_eq!(
        store.get_agent(&agent.id).await.unwrap(),
        Some(agent.clone())
    );
    agent
}

fn mutation(current: &Sandbox, next: Sandbox, at: &str) -> SandboxLifecycleMutation {
    SandboxLifecycleMutation {
        guard: SandboxMutationGuard::capture(current),
        sandbox: next,
        agents: vec![],
        agent_scope: SandboxLifecycleAgentScope::Touched,
        appended_at: at.into(),
        events: vec![],
    }
}

fn begin(current: &Sandbox) -> SandboxLifecycleMutation {
    let mut next = current.clone();
    next.begin_checkpoint_capture(NOW.into()).unwrap();
    mutation(current, next, NOW)
}

async fn advance_capture(store: &MongoSandboxStore, current: &mut Sandbox, next: Sandbox) {
    store
        .commit_sandbox_lifecycle(mutation(current, next.clone(), NOW))
        .await
        .unwrap();
    *current = next;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn checkpoint_capture_holds_every_writer_until_exact_resume_acknowledgement() {
    let (client, name) = database("capture_writer_debt").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (parent, mut workspace, agent) = capture_fixture(&store, "writer_debt").await;
    let stale_input = begin_stored_conversation_turn(&store, agent.clone()).await;
    let request = begin(&parent);
    store
        .commit_sandbox_lifecycle(request.clone())
        .await
        .unwrap();
    let mut current = request.sandbox;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    assert_eq!(current.status, SandboxStatus::Active);
    assert_eq!(
        store.get_agent(&agent.id).await.unwrap(),
        Some(agent.clone())
    );
    assert_eq!(
        store.get_workspace(&workspace.id).await.unwrap(),
        Some(workspace.clone())
    );
    assert_eq!(
        store.commit_agent_conversation(stale_input).await,
        Err(SandboxStoreError::CheckpointInProgress)
    );
    let input = begin_stored_conversation_turn(&store, agent.clone()).await;
    assert_eq!(
        store.commit_agent_conversation(input).await,
        Err(SandboxStoreError::CheckpointInProgress)
    );
    assert_eq!(
        store
            .admit_agent(agent_admission(&workspace, "capture-new", "capture_new"))
            .await,
        Err(SandboxStoreError::SandboxNotReady)
    );
    assert_eq!(
        store
            .admit_workspace(workspace_admission(super::workspace(
                &current,
                "wks_capture_new",
                "new-project"
            )))
            .await,
        Err(SandboxStoreError::SandboxNotReady)
    );
    assert_eq!(
        store
            .begin_workspace_removal(&workspace.id, &parent.owner, NOW.into())
            .await,
        Err(SandboxStoreError::SandboxNotReady)
    );

    let agent = schedule_stop_writer(&store, agent, None).await;
    let revision = workspace.revision;
    workspace
        .transition(WorkspaceStatus::Removing, NOW.into(), None)
        .unwrap();
    workspace.work = WorkspaceWorkState::new(NOW.into());
    store
        .save_workspace(revision, workspace.clone())
        .await
        .unwrap();
    let revision = current.revision;
    current.work.ready_at = NOW.into();
    current.revision += 1;
    store.save_sandbox(revision, current.clone()).await.unwrap();
    assert_no_writer_claims(&store, &current, &workspace, &agent).await;

    let mut claimed = current.clone();
    claimed
        .claim_checkpoint_capture("capture".into(), NOW.into(), MINUTE.into())
        .unwrap();
    advance_capture(&store, &mut current, claimed).await;
    assert_no_writer_claims(&store, &current, &workspace, &agent).await;
    let capture = current.lifecycle.checkpoint_capture.as_ref().unwrap();
    let capture_id = capture.capture_id.clone();
    let fence = capture.work.lease.as_ref().unwrap().fence;
    let mut releasing = current.clone();
    releasing
        .require_checkpoint_writer_resume("capture", fence, NOW.into())
        .unwrap();
    advance_capture(&store, &mut current, releasing).await;
    assert_eq!(
        current
            .lifecycle
            .checkpoint_capture
            .as_ref()
            .unwrap()
            .capture_id,
        capture_id
    );
    assert_no_writer_claims(&store, &current, &workspace, &agent).await;

    let mut claimed = current.clone();
    claimed
        .claim_checkpoint_capture("resume".into(), NOW.into(), MINUTE.into())
        .unwrap();
    advance_capture(&store, &mut current, claimed).await;
    let fence = current
        .lifecycle
        .checkpoint_capture
        .as_ref()
        .unwrap()
        .work
        .lease
        .as_ref()
        .unwrap()
        .fence;
    let mut complete = current.clone();
    complete
        .complete_checkpoint_writer_resume("resume", fence, NOW.into())
        .unwrap();
    advance_capture(&store, &mut current, complete).await;
    assert!(current.lifecycle.checkpoint_capture.is_none());
    assert!(store
        .claim_sandbox_work(&current.id, "normal", NOW.into(), work_lease_deadline())
        .await
        .unwrap()
        .is_some());
    assert!(store
        .claim_workspace_work(&workspace.id, "normal", NOW.into(), work_lease_deadline())
        .await
        .unwrap()
        .is_some());
    assert!(store
        .claim_agent_work(&agent.id, "normal", NOW.into(), MINUTE.into())
        .await
        .unwrap()
        .is_some());
    client.database(&name).drop().await.unwrap();
}

async fn assert_no_writer_claims(
    store: &MongoSandboxStore,
    parent: &Sandbox,
    workspace: &Workspace,
    agent: &Agent,
) {
    assert!(store
        .claim_sandbox_work(
            &parent.id,
            "writer",
            TWO_MINUTES.into(),
            work_lease_deadline()
        )
        .await
        .unwrap()
        .is_none());
    assert!(store
        .claim_workspace_work(
            &workspace.id,
            "writer",
            TWO_MINUTES.into(),
            work_lease_deadline()
        )
        .await
        .unwrap()
        .is_none());
    assert!(store
        .claim_agent_work(
            &agent.id,
            "writer",
            TWO_MINUTES.into(),
            "2026-09-05T00:03:00Z".into()
        )
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn checkpoint_capture_begin_refuses_pending_and_expired_child_writer_work() {
    let (client, name) = database("capture_pending_writer").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    for (kind, expired) in [
        ("agent", false),
        ("agent", true),
        ("workspace", false),
        ("workspace", true),
    ] {
        let (parent, mut workspace, agent) =
            capture_fixture(&store, &format!("{kind}_{expired}")).await;
        if kind == "agent" {
            schedule_stop_writer(&store, agent, expired.then_some(MINUTE)).await;
        } else {
            let revision = workspace.revision;
            workspace.work = WorkspaceWorkState::new(NOW.into());
            workspace.status = WorkspaceStatus::Removing;
            if expired {
                workspace
                    .claim_work("old".into(), NOW, MINUTE.into())
                    .unwrap();
            }
            workspace.revision += 1;
            store.save_workspace(revision, workspace).await.unwrap();
        }
        let mut next = parent.clone();
        next.begin_checkpoint_capture(TWO_MINUTES.into()).unwrap();
        assert_eq!(
            store
                .commit_sandbox_lifecycle(mutation(&parent, next, TWO_MINUTES))
                .await,
            Err(SandboxStoreError::Conflict)
        );
        assert_eq!(
            store.get_sandbox(&parent.id).await.unwrap(),
            Some(parent.clone())
        );
        assert!(store
            .sandbox_events(&parent.id, 0, 10)
            .await
            .unwrap()
            .is_empty());
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn generic_sandbox_saves_cannot_create_or_erase_checkpoint_capture_debt() {
    let (client, name) = database("capture_generic_guard").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (parent, _, _) = capture_fixture(&store, "generic_guard").await;
    let request = begin(&parent);
    assert_generic_save_rejected(&store, &parent, request.sandbox.clone()).await;
    store
        .commit_sandbox_lifecycle(request.clone())
        .await
        .unwrap();
    let current = request.sandbox;
    let mut erased = current.clone();
    erased.lifecycle.checkpoint_capture = None;
    erased.revision += 1;
    assert_generic_save_rejected(&store, &current, erased).await;
    client.database(&name).drop().await.unwrap();
}

async fn assert_generic_save_rejected(store: &MongoSandboxStore, current: &Sandbox, next: Sandbox) {
    let events = store.sandbox_events(&current.id, 0, 10).await.unwrap();
    assert_eq!(
        store.save_sandbox(current.revision, next.clone()).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store
            .commit(SandboxTransaction::SaveSandboxAndAppend {
                command_revival: None,
                released_runtime: None,
                expected_revision: current.revision,
                sandbox: Box::new(next),
                event_at: NOW.into(),
                event: SandboxEventKind::StatusChanged {
                    from: current.status,
                    to: current.status,
                },
            })
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store.get_sandbox(&current.id).await.unwrap(),
        Some(current.clone())
    );
    assert_eq!(
        store.sandbox_events(&current.id, 0, 10).await.unwrap(),
        events
    );
}
