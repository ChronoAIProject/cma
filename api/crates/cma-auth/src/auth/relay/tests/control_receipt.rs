use super::*;
use crate::auth::test_resources;
use async_trait::async_trait;
use axum::{body::Body, extract::Request, middleware};
use cma_conversation_service::agent_command_service::AgentCommandService;
use layer1_public::{agent_page::AgentPageOrigin, responses::v2};
use layer2_core::{
    resource_access::{
        ResourceAccessService, ResourceAccessSnapshot, ResourceAccessStore,
        ResourceAccessStoreError, ResourceShare, ResourceShareStore, ResourceTarget, ShareMutation,
        ShareMutationReceipt,
    },
    sandbox::{
        store::{
            AgentStore, InMemorySandboxStore, PageRequest, SandboxStore, WorkspaceStore,
            WorktreeStore,
        },
        AgentListQuery, AgentReadService, AgentStatus, OwnerSandboxQuery, Sandbox,
        SandboxResourceReadError, SandboxResourceReader, SandboxResourceReading,
    },
};
use tower::ServiceExt;

struct PermissionReadGate {
    store: Arc<InMemorySandboxStore>,
    reads: AtomicUsize,
    pause_at: usize,
    entered: Notify,
    resume: Notify,
}

#[async_trait]
impl ResourceAccessStore for PermissionReadGate {
    async fn resource_access_observation_snapshot(
        &self,
        target: &ResourceTarget,
    ) -> Result<ResourceAccessSnapshot, ResourceAccessStoreError> {
        let read = self.reads.fetch_add(1, Ordering::Relaxed);
        assert!(read < 2, "unexpected extra receipt permission read");
        if read == self.pause_at {
            self.entered.notify_one();
            self.resume.notified().await;
        }
        self.store
            .resource_access_observation_snapshot(target)
            .await
    }

    async fn resource_access_snapshot(
        &self,
        _: &ResourceTarget,
    ) -> Result<ResourceAccessSnapshot, ResourceAccessStoreError> {
        panic!("receipt lookup must use observation reads")
    }

    async fn organization_sandboxes(
        &self,
        _: &SubjectId,
        _: &OwnerSandboxQuery,
    ) -> Result<Vec<ResourceAccessSnapshot>, ResourceAccessStoreError> {
        panic!("receipt lookup does not list sandboxes")
    }

    async fn shared_sandboxes(
        &self,
        _: &SubjectId,
        _: &[SubjectId],
        _: &OwnerSandboxQuery,
    ) -> Result<Vec<ResourceAccessSnapshot>, ResourceAccessStoreError> {
        panic!("receipt lookup does not list shared sandboxes")
    }

    async fn organization_agents(
        &self,
        _: &SubjectId,
        _: &AgentListQuery,
        _: &PageRequest,
    ) -> Result<Vec<ResourceAccessSnapshot>, ResourceAccessStoreError> {
        panic!("receipt lookup does not list agents")
    }
}

#[async_trait]
impl ResourceShareStore for PermissionReadGate {
    async fn share_mutation_receipt(
        &self,
        _: &str,
    ) -> Result<Option<ShareMutationReceipt>, ResourceAccessStoreError> {
        panic!("receipt lookup does not read share mutations")
    }

    async fn mutate_share(
        &self,
        _: ShareMutation,
    ) -> Result<ShareMutationReceipt, ResourceAccessStoreError> {
        panic!("receipt lookup does not mutate shares")
    }

    async fn resource_share(
        &self,
        _: &str,
    ) -> Result<Option<ResourceShare>, ResourceAccessStoreError> {
        panic!("receipt lookup uses the resource permission snapshot")
    }
}

struct NoRuntimeResources;

#[async_trait]
impl SandboxResourceReader for NoRuntimeResources {
    async fn sandbox_resources(
        &self,
        _: &Sandbox,
    ) -> Result<SandboxResourceReading, SandboxResourceReadError> {
        panic!("receipt lookup does not read runtime resources")
    }
}

async fn receipt_router(fixture: &Fixture, pause_at: usize) -> (Router, Arc<PermissionReadGate>) {
    let store = Arc::new(InMemorySandboxStore::default());
    store
        .create_sandbox(test_resources::sandbox("sandbox", "owner"))
        .await
        .unwrap();
    store
        .create_workspace(test_resources::workspace("workspace", "sandbox", "owner"))
        .await
        .unwrap();
    store
        .create_worktree(test_resources::worktree(
            "worktree",
            "workspace",
            "sandbox",
            "fixture",
            "owner",
        ))
        .await
        .unwrap();
    let mut agent = test_resources::agent(
        "fixture",
        "worktree",
        "workspace",
        "sandbox",
        "owner",
        AgentStatus::Ready,
    );
    agent.conversation.conversation_id = Some("fixture-conversation".into());
    agent.conversation.runtime_generation = Some(1);
    store.create_agent(agent).await.unwrap();
    let permission = Arc::new(PermissionReadGate {
        store: store.clone(),
        reads: AtomicUsize::new(0),
        pause_at,
        entered: Notify::new(),
        resume: Notify::new(),
    });
    let access = Arc::new(ResourceAccessService::new(
        permission.clone(),
        fixture.auth.clone(),
    ));
    let commands = AgentCommandService::new(store.clone(), access, fixture.auth.clone());
    let state = v2::ResponsesV2State::new(
        AgentPageOrigin::new("https://cma.example").unwrap(),
        commands,
        AgentReadService::new(store, Arc::new(NoRuntimeResources)),
    )
    .with_control_receipt_lookup(true);
    let app = v2::router(state)
        .layer(middleware::from_fn_with_state(
            fixture.auth.clone(),
            crate::auth::attach_subject,
        ))
        .layer(middleware::from_fn(v2::bound_control_receipt_request));
    (app, permission)
}

#[derive(Clone, Copy, Debug)]
enum Change {
    None,
    Generation,
    RemoveTokens,
    Logout,
    StoreUnavailable,
}

fn receipt_request(fixture: &Fixture) -> Request {
    let mut request = Request::builder()
        .method(Method::POST)
        .uri("/api/v2/agents/fixture/responses/original/controls/lookup")
        .body(Body::from(
            json!({
                "turn_sequence": 1,
                "expected_agent_revision": 1,
                "command": {"type": "cancel"},
            })
            .to_string(),
        ))
        .unwrap();
    request.headers_mut().extend(fixture.headers.clone());
    request
        .headers_mut()
        .insert("content-type", "application/json".parse().unwrap());
    request
        .headers_mut()
        .insert("idempotency-key", "original-cancel".parse().unwrap());
    request
}

async fn lookup_during(change: Change) -> (StatusCode, serde_json::Value) {
    let fixture = Fixture::new(crate::http_projection_fixture::PROJECTION, true).await;
    let (app, permission) = receipt_router(&fixture, 1).await;
    let mut response = std::pin::pin!(app.oneshot(receipt_request(&fixture)));
    tokio::select! {
        _ = permission.entered.notified() => {}
        early = &mut response => {
            let early = early.unwrap();
            let status = early.status();
            let body = axum::body::to_bytes(early.into_body(), 4096).await.unwrap();
            let reads = permission.reads.load(Ordering::Relaxed);
            panic!("lookup returned {status} after {reads} permission reads: {}", String::from_utf8_lossy(&body));
        }
    }
    // Simulate another process updating the durable store without invalidating
    // the identity evidence held by the process serving the request.
    let before_release = fixture.provider_calls();
    match change {
        Change::None => {}
        Change::Generation | Change::RemoveTokens => {
            let mut state = fixture
                .store
                .subject(&fixture.context.caller.subject)
                .await
                .unwrap()
                .unwrap();
            state.revision += 1;
            if matches!(change, Change::RemoveTokens) {
                state.tokens = None;
            } else {
                state.token_generation += 1;
            }
            fixture.store.put_subject(state).await.unwrap();
        }
        Change::Logout => fixture.logout().await,
        Change::StoreUnavailable => fixture.store.set_unavailable(true),
    }
    permission.resume.notify_one();
    let response = response.await.unwrap();
    assert_eq!(fixture.provider_calls(), before_release);
    assert_eq!(response.headers()["cache-control"], "private, no-store");
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 4096)
        .await
        .unwrap();
    (status, serde_json::from_slice(&body).unwrap())
}

#[tokio::test]
async fn control_receipt_rejects_replaced_generation_during_final_permission_read() {
    let (status, body) = lookup_during(Change::Generation).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    assert!(body["error"].is_object());
}

#[tokio::test]
async fn control_receipt_rejects_removed_credential_during_final_permission_read() {
    let (status, body) = lookup_during(Change::RemoveTokens).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    assert!(body["error"].is_object());
}

#[tokio::test]
async fn control_receipt_preserves_unchanged_login_and_reports_logout_and_store_failure() {
    assert_eq!(
        lookup_during(Change::None).await,
        (StatusCode::OK, json!({"state":"unknown"}))
    );
    for (change, expected) in [
        (Change::Logout, StatusCode::UNAUTHORIZED),
        (Change::StoreUnavailable, StatusCode::SERVICE_UNAVAILABLE),
    ] {
        let (status, body) = lookup_during(change).await;
        assert_eq!(status, expected, "{change:?}: {body}");
        assert!(body["error"].is_object());
    }
}

mod direct_api_key;
