use super::*;
use crate::config::ControlAdmissionConfig;
use crate::control_admission::{self, AdmissionClock, Policy, SharedControlRate};
use crate::projections::{AgentProjectionServices, UnavailableSandboxResources};
use crate::sandbox::worker_tests::native_suspension_tests::reopen_retirement_tests::{
    hierarchy_state, Operations,
};
use crate::sandbox::workspace_worker::{
    WorkspaceWorker, WorkspaceWorkerConfig, WorkspaceWorkerDependencies,
};
use axum::{
    body::Body,
    http::{header, Method, Request, StatusCode},
    response::Response,
    Router,
};
use layer2_core::sandbox::store::{
    AgentAdmission, AgentAdmissionStore, AgentLogStore, WorktreeStore,
};
use layer2_core::sandbox::{
    AgentLogKind, AgentOrigin, AgentStopReason, WorkspaceStatus, WorktreeStatus,
};
use layer2_core::WorktreeId;
use std::time::Instant;
use tower::ServiceExt;

struct FirstStopThrottled(AtomicBool);

#[async_trait::async_trait]
impl SharedControlRate for FirstStopThrottled {
    async fn charge(&self, _: &str, _: u32, _: u32) -> Result<Option<u64>, ()> {
        Ok(self.0.swap(false, Ordering::SeqCst).then_some(1))
    }
}

struct AdmissionTime(Mutex<Instant>);

impl AdmissionClock for AdmissionTime {
    fn now(&self) -> Instant {
        *self.0.lock().unwrap()
    }
}

async fn owner_request(
    routes: &Router,
    owner: &SubjectId,
    method: Method,
    uri: String,
    key: &str,
) -> Response {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .header("Idempotency-Key", key)
        .body(Body::from("{}"))
        .unwrap();
    request
        .extensions_mut()
        .insert(layer1_public::AuthenticatedSubject(owner.clone()));
    request.extensions_mut().insert(Authorization::new([
        Capability::UseOwnSandboxes,
        Capability::DeleteOwnSandbox,
    ]));
    routes.clone().oneshot(request).await.unwrap()
}

#[tokio::test]
async fn retirement_removes_workspace_after_stopping_an_agent_with_first_worktree_debt() {
    let (fixture, active, siblings, prepared_at) = active_siblings().await;
    let store = &fixture.harness.store;
    let sibling = &siblings[0];
    let workspace_id = &sibling.workspace_id;
    let mut now = prepared_at.max(SystemTime::now()) + Duration::from_secs(1);
    let agent = store
        .admit_agent(AgentAdmission {
            binding: None,
            created_by: None,
            owner: active.owner.clone(),
            workspace_id: workspace_id.clone(),
            agent_id: layer2_core::AgentId::generate(),
            worktree_id: WorktreeId::generate(),
            profile: sibling.profile.clone(),
            capabilities: sibling.capabilities.clone(),
            title: None,
            first_message: None,
            origin: AgentOrigin::Manual,
            creation_key: "retiring-first-worktree".into(),
            event_at: rfc3339_at(now),
        })
        .await
        .unwrap()
        .creation()
        .agent
        .clone();
    let child_worker = child_worker(&fixture, None, "retiring-child");
    fixture
        .harness
        .backend
        .lose_next_response(WireOperation::AddWorktree);
    assert!(child_worker.run_one(&agent.id, now).await.unwrap());
    let starting = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(starting.status, AgentStatus::Starting);
    assert_eq!(starting.work.step, AgentWorkStep::AddWorktree);
    assert!(starting.work.receipts.is_empty());
    let [debt] = &starting.work.cleanup_debt[..] else {
        panic!("expected one durable AddWorktree intent after the lost reply");
    };
    assert_eq!(debt.step, AgentWorkStep::AddWorktree);
    assert!(fixture
        .harness
        .backend
        .requests()
        .await
        .iter()
        .any(|(_, request)| {
            matches!(request, RequestFrame::AddWorktree(frame)
            if frame.request.operation_id == debt.operation_id
                && frame.request.request_sha256 == debt.request_sha256)
        }));

    let admission_time = Arc::new(AdmissionTime(Mutex::new(Instant::now())));
    let policy = Arc::new(Policy::new(
        ControlAdmissionConfig {
            enabled: true,
            ..Default::default()
        },
        Arc::new(FirstStopThrottled(AtomicBool::new(true))),
        admission_time.clone(),
    ));
    let agent_routes = AgentProjectionServices::new(
        layer1_public::agent_page::AgentPageOrigin::new("https://cma.example").unwrap(),
        store.clone(),
        Arc::new(InMemoryProfileStore::default()),
        fixture.harness.registry.clone(),
        Arc::new(UnavailableSandboxResources),
        sibling.capabilities.clone(),
    )
    .router(Arc::new(Operations));
    let routes = layer1_public::rest::hierarchy_router(hierarchy_state(&fixture))
        .merge(control_admission::routes(agent_routes, Some(policy)));
    for (uri, key) in [
        (
            format!("/api/v1/workspaces/{workspace_id}"),
            "remove-workspace",
        ),
        (format!("/api/v1/sandboxes/{}", active.id), "retire-sandbox"),
    ] {
        let response = owner_request(&routes, &active.owner, Method::DELETE, uri, key).await;
        assert_eq!(response.status(), StatusCode::ACCEPTED, "{key}");
    }
    let parent_worker = parent_worker(&fixture);
    now += Duration::from_secs(1);
    assert!(parent_worker.run_one(&active.id, now).await.unwrap());
    let stopping = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(stopping.status, AgentStatus::Starting);
    assert_eq!(stopping.work.step, AgentWorkStep::FenceInteraction);
    assert_eq!(
        stopping.requested_stop_reason,
        Some(AgentStopReason::SandboxRetired)
    );

    let stop_uri = format!("/api/v1/agents/{}/stop", agent.id);
    let stop = || {
        owner_request(
            &routes,
            &active.owner,
            Method::POST,
            stop_uri.clone(),
            "owner-stop",
        )
    };
    let limited = stop().await;
    assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(limited.headers()[header::RETRY_AFTER], "1");
    assert_eq!(
        store.get_agent(&agent.id).await.unwrap(),
        Some(stopping.clone())
    );
    *admission_time.0.lock().unwrap() += Duration::from_secs(1);
    assert_eq!(stop().await.status(), StatusCode::ACCEPTED);
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(stopping));

    for _ in 0..20 {
        now += Duration::from_secs(6);
        for id in std::iter::once(&agent.id).chain(siblings.iter().map(|agent| &agent.id)) {
            child_worker.run_one(id, now).await.unwrap();
        }
        parent_worker.run_one(&active.id, now).await.unwrap();
        if fixture.harness.stored(&active.id).await.status == SandboxStatus::Retired {
            break;
        }
    }
    let retired = fixture.harness.stored(&active.id).await;
    assert_eq!(retired.status, SandboxStatus::Retired);
    assert!(retired.runtime.is_none());
    assert!(retired.lifecycle.home.as_ref().unwrap().released);
    assert!(fixture
        .harness
        .adapter
        .runtime_inventory()
        .await
        .unwrap()
        .is_empty());

    let stopped = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert_eq!(stopped.stop_reason, Some(AgentStopReason::SandboxRetired));
    assert_eq!(stopped.work.cleanup_debt, starting.work.cleanup_debt);
    let tree = store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tree.status, WorktreeStatus::Failed);
    let effects = fixture.harness.backend.requests().await;
    let workspace_worker = WorkspaceWorker::new(
        WorkspaceWorkerDependencies {
            store: store.clone(),
            adapter: fixture.harness.adapter.clone(),
        },
        WorkspaceWorkerConfig::new("retiring-workspace", "test"),
    );
    // Let the Workspace cascade retry with the original runtime already absent.
    for _ in 0..12 {
        now += Duration::from_secs(60);
        workspace_worker.run_one(workspace_id, now).await.unwrap();
        child_worker.run_one(&sibling.id, now).await.unwrap();
        child_worker.run_one(&agent.id, now).await.unwrap();
    }
    let cleaned = store.get_agent(&agent.id).await.unwrap().unwrap();
    let tree = store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let workspace = store.get_workspace(workspace_id).await.unwrap().unwrap();
    let failure = store
        .agent_log(&agent.id, 0, 40)
        .await
        .unwrap()
        .into_iter()
        .rev()
        .find_map(|entry| match entry.kind {
            AgentLogKind::WorkStepFailed { step, failure } => {
                Some((step, failure.class, failure.detail))
            }
            _ => None,
        });
    assert_eq!(
        store.get_agent(&sibling.id).await.unwrap().unwrap().status,
        AgentStatus::Deleted
    );
    assert_eq!(
        (cleaned.status, tree.status, workspace.status),
        (
            AgentStatus::Deleted,
            WorktreeStatus::Removed,
            WorkspaceStatus::Removed
        ),
        "step={:?}, attempts={}, outstanding_debts={}, last_failure={failure:?}",
        cleaned.work.step,
        cleaned.work.attempts,
        cleaned.work.cleanup_debt.len()
    );
    assert!(cleaned.work.cleanup_debt.is_empty());
    assert_eq!(cleaned.work.receipts, stopped.work.receipts);
    assert_eq!(cleaned.stop_reason, stopped.stop_reason);
    assert_eq!(cleaned.stopped_at, stopped.stopped_at);
    assert_eq!(fixture.harness.backend.requests().await, effects);
}
