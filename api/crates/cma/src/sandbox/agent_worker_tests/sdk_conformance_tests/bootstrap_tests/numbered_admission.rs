use layer2_core::sandbox::AgentBootstrapPolicy as _;
use super::*;
use crate::sandbox::agent_worker::ScheduleOutcome;
use crate::sandbox::lifecycle_failure::{LifecycleAttempt, Phase};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{AgentAdmissionResult, SandboxStoreError};

impl<S: FixtureStore> BootstrapHarness<S> {
    pub(super) fn admission(&self, first: Option<&str>) -> AgentAdmission {
        let h = &self.harness;
        let origin = AgentOrigin::Lifecycle {
            operation_id: OPERATION.into(),
        };
        let key = format!(
            "lifecycle:{}",
            layer2_core::profiles::content_digest(&origin).unwrap()
        );
        let stamp = rfc3339_at(h.now);
        AgentAdmission {
            binding: None,
            created_by: first.map(|_| layer2_core::resource_access::ResourceActor::Human {
                subject: h.workspace.owner.clone(),
            }),
            owner: h.workspace.owner.clone(),
            workspace_id: h.workspace.id.clone(),
            agent_id: AgentId::generate(),
            worktree_id: WorktreeId::generate(),
            profile: agent_profile(vec![]),
            capabilities: RuntimeCapabilities::new([
                RuntimeCapability::Conversation,
                RuntimeCapability::Steer,
                RuntimeCapability::Interrupt,
                RuntimeCapability::Usage,
                RuntimeCapability::Resources,
            ]),
            title: None,
            first_message: first.map(|text| {
                let mut message = FirstMessageRecord::new(&key, text, &stamp).unwrap();
                message.purpose = Some(layer2_core::sandbox::FirstMessagePurpose::Task);
                message
            }),
            origin,
            creation_key: key,
            event_at: stamp,
        }
    }
}

#[tokio::test]
async fn bootstrap_preparing_workspace_refuses_unrelated_agent_creation() {
    enum Refusal {
        ExistingWorkspace,
        DifferentOrigin,
        MissingLease,
        RollingBack,
    }

    for case in [
        Refusal::ExistingWorkspace,
        Refusal::DifferentOrigin,
        Refusal::MissingLease,
        Refusal::RollingBack,
    ] {
        let fixture = BootstrapHarness::new().await;
        let h = &fixture.harness;
        let mut admission = fixture.admission(None);
        let mut parent = h
            .store
            .get_sandbox(&h.workspace.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        let revision = parent.revision;
        assert!(admission.admits_bootstrap(&h.workspace, &parent));
        match case {
            Refusal::ExistingWorkspace => {
                fixture.activate_sandbox().await;
                admission.origin = AgentOrigin::Manual;
                admission.creation_key = "ordinary-create".into();
            }
            Refusal::DifferentOrigin => {
                admission.origin = AgentOrigin::Lifecycle {
                    operation_id: "other-bootstrap".into(),
                };
                admission.creation_key = format!(
                    "lifecycle:{}",
                    layer2_core::profiles::content_digest(&admission.origin).unwrap()
                );
            }
            Refusal::MissingLease => {
                parent.hydrate_operation_lease(None);
                parent.revision += 1;
                h.store.save_sandbox(revision, parent).await.unwrap();
            }
            Refusal::RollingBack => {
                let mut lease = parent.operation_lease().unwrap().clone();
                lease.phase = OpExecPhase::FencingRollback;
                parent.hydrate_operation_lease(Some(lease));
                parent.revision += 1;
                h.store.save_sandbox(revision, parent).await.unwrap();
            }
        }
        let before = h.store.get_sandbox(&h.workspace.sandbox_id).await.unwrap();
        assert!(!admission.admits_bootstrap(&h.workspace, before.as_ref().unwrap()));
        assert_eq!(
            h.store.admit_agent(admission).await.unwrap_err(),
            SandboxStoreError::WorkspaceNotReady
        );
        assert!(h
            .store
            .list_agents(&h.workspace.owner, &Default::default())
            .await
            .unwrap()
            .items
            .is_empty());
        assert!(h
            .store
            .list_worktrees(&h.workspace.id, &Default::default())
            .await
            .unwrap()
            .items
            .is_empty());
        assert_eq!(
            h.store.get_sandbox(&h.workspace.sandbox_id).await.unwrap(),
            before
        );
        assert_eq!(
            h.store
                .get_workspace(&h.workspace.id)
                .await
                .unwrap()
                .as_ref(),
            Some(&h.workspace)
        );
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable local replica set"]
async fn bootstrap_mongo_numbered_create_reserves_once_and_opens_only_after_ready() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    assert!(uri.starts_with("mongodb://127.0.0.1:") || uri.starts_with("mongodb://localhost:"));
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let fixture = ScopedBootstrap::with_client(client.clone()).await;
    let h = &fixture.bootstrap.harness;
    h.backend.record_receiver_observations();
    let parent = h
        .store
        .get_sandbox(&h.workspace.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let create = parent.operation_lease().unwrap();
    assert_eq!(create.op_kind, MajorOpKind::ProvisionSandbox);
    assert_eq!(create.op_id, format!("create:{}", parent.id));
    assert!(parent.accepts_lifecycle_bootstrap(OPERATION));
    assert_eq!(h.workspace.status, WorkspaceStatus::Preparing);
    assert_eq!(h.workspace.resolved_commit, None);

    let admission = fixture.bootstrap.admission(None);
    let admitted = h.store.admit_agent(admission.clone()).await.unwrap();
    assert!(matches!(&admitted, AgentAdmissionResult::Created(_)));
    let agent = &admitted.creation().agent;
    let worktree = &admitted.creation().worktree;
    assert_eq!(agent.status, AgentStatus::Starting);
    assert_eq!(worktree.status, WorktreeStatus::Creating);
    assert!(worktree.base_commit.is_empty());
    assert_eq!(
        agent.bootstrap_lineage(&parent, &h.workspace),
        Some(OPERATION)
    );
    let replay = h.store.admit_agent(admission).await.unwrap();
    assert!(matches!(&replay, AgentAdmissionResult::Existing(_)));
    assert_eq!(replay.creation().agent.id, agent.id);
    assert_eq!(replay.creation().worktree.id, worktree.id);

    let _owner = fixture.authority(agent).await;
    let pending = h.stored(&agent.id).await;
    let start = pending.operation_lease().unwrap();
    assert_eq!(start.op_kind, MajorOpKind::StartAgent);
    assert_eq!(start.deadline_at_ms - start.lease_until_ms, 60_000);
    let attempt = LifecycleAttempt::new(Phase::Execution, Some(&agent.id));
    let before = h.backend.requests().await.len();
    assert_eq!(
        h.worker
            .run_scheduled_outcome(&agent.id, SystemTime::now(), &attempt)
            .await
            .unwrap(),
        ScheduleOutcome::Idle
    );
    assert_eq!(h.stored(&agent.id).await, pending);
    assert_eq!(h.backend.requests().await.len(), before);

    fixture.bootstrap.activate_sandbox().await;
    assert_ordinary_create_conflict(&fixture, &client).await;
    fixture.bootstrap.ready().await;
    assert_eq!(
        h.worker
            .run_scheduled_outcome(&agent.id, SystemTime::now(), &attempt)
            .await
            .unwrap(),
        ScheduleOutcome::Completed
    );
    let ready = h.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(ready.worktree_id, worktree.id);
    let opens = h.backend.open_agent_complete_observations();
    let [open] = opens.as_slice() else {
        panic!("expected one receiver Open, observed {}", opens.len());
    };
    assert_eq!(
        open.request.request.rt_op_id,
        start
            .effect_keys(agent.id.as_str())
            .supervisor_operation_key("open_agent_complete")
            .as_str()
    );
    assert_eq!(
        Some(&open.request.request.resources.base),
        fixture.bootstrap.ready_workspace.resolved_commit.as_ref()
    );
    assert_eq!(
        h.worker
            .run_scheduled_outcome(&agent.id, SystemTime::now(), &attempt)
            .await
            .unwrap(),
        ScheduleOutcome::Idle
    );
    assert_eq!(h.backend.open_agent_complete_observations().len(), 1);
    fixture.database.drop().await.unwrap();
}

async fn assert_ordinary_create_conflict(fixture: &ScopedBootstrap, client: &mongodb::Client) {
    use axum::body::{to_bytes, Body};
    use layer1_public::rest::{agent_router, AgentRoutesState};

    let h = &fixture.bootstrap.harness;
    let (services, _) = projection_components(h, None).await;
    let route = authenticated(
        agent_router(AgentRoutesState::new(
            layer1_public::agent_page::AgentPageOrigin::new("https://cma.example").unwrap(),
            services.agents(),
            services.reads(),
            services.operations(),
            Arc::new(
                crate::store::MongoOperationStore::open_for_test(client, fixture.database.name())
                    .await
                    .unwrap(),
            ),
        )),
        h,
    );
    let profile = agent_profile(vec![]);
    let body = json!({"agent_profile": {"id": profile.id, "revision": profile.revision}});
    let response = route
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/workspaces/{}/agents", h.workspace.id))
                .header("authorization", TEST_BEARER)
                .header("content-type", "application/json")
                .header("idempotency-key", "ordinary-create-before-workspace-ready")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(body["code"], "workspace_not_ready");
    assert_eq!(
        h.store
            .list_agents(&h.workspace.owner, &Default::default())
            .await
            .unwrap()
            .items
            .len(),
        1
    );
    assert_eq!(
        h.store
            .list_worktrees(&h.workspace.id, &Default::default())
            .await
            .unwrap()
            .items
            .len(),
        1
    );
}
