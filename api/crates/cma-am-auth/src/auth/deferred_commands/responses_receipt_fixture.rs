use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use axum::{
    body::Body,
    http::{header, Method, Request, StatusCode},
    middleware, Router,
};
use layer1_public::{agent_page::AgentPageOrigin, responses::v2};
use layer2_core::account_deletion::AccountStanding;
use layer2_core::resource_access::ResourceAccessService;
use layer2_core::sandbox::agent_io::{
    AgentCommandService, AgentCommandWorkerStore, CommandFailureCode,
};
use layer2_core::sandbox::store::{
    AgentStore, InMemorySandboxStore, PageRequest, SandboxStore, WorkspaceStore, WorktreeStore,
};
use layer2_core::sandbox::{
    AgentReadService, AgentStatus, Sandbox, SandboxResourceReadError, SandboxResourceReader,
    SandboxResourceReading,
};
use layer2_core::SubjectId;
use serde_json::Value;
use tower::ServiceExt;

use super::test_fixture::DeferredFixture;
use super::SubjectAuthState;
use crate::auth::persistence::{AuthStore, BrowserLogin, SecretDigest};
use crate::auth::test_resources;

struct NoRuntimeResources;

#[async_trait::async_trait]
impl SandboxResourceReader for NoRuntimeResources {
    async fn sandbox_resources(
        &self,
        _: &Sandbox,
    ) -> Result<SandboxResourceReading, SandboxResourceReadError> {
        Ok(SandboxResourceReading::default())
    }
}

pub(super) struct ResponsesHarness {
    pub(super) auth_fixture: DeferredFixture,
    pub(super) sandbox_store: Arc<InMemorySandboxStore>,
    pub(super) access: Arc<ResourceAccessService>,
    pub(super) app: Router,
    pub(super) raw_v2: Router,
    pub(super) cookie: String,
}

impl ResponsesHarness {
    pub(super) fn new() -> Pin<Box<dyn Future<Output = (Self, SubjectAuthState)>>> {
        Self::with_read_only_input_receipts(false)
    }

    pub(super) fn with_read_only_input_receipts(
        enabled: bool,
    ) -> Pin<Box<dyn Future<Output = (Self, SubjectAuthState)>>> {
        Self::configured(enabled, false, None)
    }

    pub(super) fn with_standing(
        standing: Arc<dyn AccountStanding>,
    ) -> Pin<Box<dyn Future<Output = (Self, SubjectAuthState)>>> {
        Self::configured(false, true, Some(standing))
    }

    fn configured(
        enabled: bool,
        runtime: bool,
        standing: Option<Arc<dyn AccountStanding>>,
    ) -> Pin<Box<dyn Future<Output = (Self, SubjectAuthState)>>> {
        Box::pin(async move {
            let mut auth_fixture = DeferredFixture::new().await;
            if let Some(standing) = standing {
                Arc::get_mut(&mut auth_fixture.auth).unwrap().standing = standing;
            }
            let state = auth_fixture.seed().await;
            let session = "browser-session-fixture";
            auth_fixture
                .store
                .put_browser_login(BrowserLogin {
                    id: SecretDigest::identify(crate::auth::AUTH_COOKIE_DOMAIN, session),
                    subject: SubjectId::new("owner"),
                    expires_at: SystemTime::now() + Duration::from_secs(3600),
                })
                .await
                .unwrap();
            let sandbox_store = Arc::new(InMemorySandboxStore::default());
            sandbox_store
                .create_sandbox(test_resources::sandbox("sandbox", "owner"))
                .await
                .unwrap();
            sandbox_store
                .create_workspace(test_resources::workspace("workspace", "sandbox", "owner"))
                .await
                .unwrap();
            sandbox_store
                .create_worktree(test_resources::worktree(
                    "worktree",
                    "workspace",
                    "sandbox",
                    "agt_fixture",
                    "owner",
                ))
                .await
                .unwrap();
            let mut agent = test_resources::agent(
                "agt_fixture",
                "worktree",
                "workspace",
                "sandbox",
                "owner",
                AgentStatus::Ready,
            );
            agent.conversation.conversation_id = Some("conv_fixture".into());
            agent.conversation.runtime_generation = Some(1);
            if runtime {
                agent.conversation.last_seq = 0;
                agent.capabilities = layer2_core::RuntimeCapabilities::new([
                    layer2_core::RuntimeCapability::Conversation,
                    layer2_core::RuntimeCapability::Interrupt,
                ]);
            }
            sandbox_store.create_agent(agent).await.unwrap();
            let access = Arc::new(
                ResourceAccessService::new(sandbox_store.clone(), auth_fixture.auth.clone())
                    .with_account_standing(auth_fixture.auth.standing.clone()),
            );
            let commands = AgentCommandService::new(
                sandbox_store.clone(),
                access.clone(),
                auth_fixture.auth.clone(),
            );
            let reads = AgentReadService::new(sandbox_store.clone(), Arc::new(NoRuntimeResources))
                .with_resource_access(access.clone());
            let raw_v2 = v2::router(
                v2::ResponsesV2State::new(
                    AgentPageOrigin::new("https://cma.example").unwrap(),
                    commands,
                    reads,
                )
                .with_read_only_input_receipts(enabled),
            );
            let app = raw_v2.clone().layer(middleware::from_fn_with_state(
                auth_fixture.auth.clone(),
                crate::auth::attach_subject,
            ));
            (
                Self {
                    auth_fixture,
                    sandbox_store,
                    access,
                    app,
                    raw_v2,
                    cookie: format!("cma_session={session}"),
                },
                state,
            )
        })
    }

    pub(super) fn send(
        &self,
        request: Request<Body>,
    ) -> Pin<Box<dyn Future<Output = axum::response::Response> + Send>> {
        let app = self.app.clone();
        Box::pin(async move { app.oneshot(request).await.unwrap() })
    }

    pub(super) async fn admit_ids(&self, key: &str, body: &Value) -> (String, String) {
        let res = self
            .send(self.request(
                Method::POST,
                "/api/v2/agents/agt_fixture/responses",
                Some(key),
                Some(body.clone()),
            ))
            .await;
        assert_eq!(res.status(), StatusCode::OK);
        let response_id = res.headers()["x-cma-response-id"].to_str().unwrap().into();
        let command_id = res.headers()["x-cma-command-id"].to_str().unwrap().into();
        (response_id, command_id)
    }

    pub(super) async fn queued_head(&self) -> layer2_core::sandbox::agent_io::AdmittedAgentCommand {
        self.sandbox_store
            .command_work_page(&PageRequest::default())
            .await
            .unwrap()
            .items
            .remove(0)
    }

    pub(super) async fn reject_authority(
        &self,
        record: &layer2_core::sandbox::agent_io::AdmittedAgentCommand,
    ) {
        self.sandbox_store
            .reject_unclaimed_command(
                &record.receipt.envelope.command_id,
                record.revision,
                CommandFailureCode::AuthorityRevoked,
                layer2_core::now_rfc3339(),
            )
            .await
            .unwrap();
    }

    pub(super) fn request(
        &self,
        method: Method,
        path: &str,
        key: Option<&str>,
        body: Option<Value>,
    ) -> Request<Body> {
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header(header::COOKIE, &self.cookie);
        if let Some(key) = key {
            builder = builder.header("idempotency-key", key);
        }
        match body {
            Some(value) => builder
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(value.to_string()))
                .unwrap(),
            None => builder.body(Body::empty()).unwrap(),
        }
    }

    pub(super) async fn json(
        &self,
        method: Method,
        path: &str,
        key: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        read_json(self.send(self.request(method, path, key, body)).await).await
    }
}

pub(super) async fn read_json(response: axum::response::Response) -> (StatusCode, Value) {
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 65_536)
        .await
        .unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

pub(super) fn sse_events(bytes: &[u8]) -> Vec<Value> {
    std::str::from_utf8(bytes)
        .unwrap()
        .split("\n\n")
        .filter_map(|frame| {
            frame
                .lines()
                .find_map(|line| line.strip_prefix("data: "))
                .map(|data| serde_json::from_str::<Value>(data).unwrap())
        })
        .collect()
}

pub(super) fn run_on_large_stack<F: Future<Output = ()> + 'static>(make: fn() -> F) {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(make());
        })
        .unwrap()
        .join()
        .unwrap();
}
