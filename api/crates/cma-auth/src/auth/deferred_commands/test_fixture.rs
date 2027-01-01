use layer2_core::sandbox::agent_io::AgentCommandPolicy as _;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use axum::{
    extract::State,
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Router,
};
use layer2_core::resource_access::{
    ResourceAccessService, ResourceAccessStore, ResourceActor, ResourceSelector,
    ResourceShareStore, ResourceTarget, ShareChange, ShareMode, ShareMutation,
};
use layer2_core::sandbox::agent_io::*;
use layer2_core::sandbox::store::{
    AgentStore, InMemorySandboxStore, SandboxStore, WorkspaceStore, WorktreeStore,
};
use layer2_core::sandbox::AgentStatus;
use layer2_core::{Authorization, Caller, Capability, SandboxId, SubjectId};
use serde_json::{json, Value};
use tokio::sync::{Notify, RwLock};

use super::*;
use crate::auth::persistence::test_observer::ObservedAuthStore;
use crate::auth::persistence::{
    DurableSubjectTokens, MemoryAuthStore, SecretValue, SubjectAuthState,
};
use crate::auth::{profile::Profile, test_resources, AuthMode, ProviderMetadata};

pub(super) const INITIAL: &str = "fixture-initial-token";
pub(super) const ROTATED: &str = "fixture-rotated-token";
pub(super) const SECOND_ROTATED: &str = "fixture-second-rotated-token";

#[derive(Default)]
pub(super) struct Gate {
    pub(super) reached: Notify,
    pub(super) release: Notify,
}

#[derive(Clone)]
pub(super) struct Reply {
    pub(super) status: StatusCode,
    pub(super) body: String,
    pub(super) gate: Option<Arc<Gate>>,
}

impl Reply {
    pub(super) fn json(body: Value) -> Self {
        Self {
            status: StatusCode::OK,
            body: body.to_string(),
            gate: None,
        }
    }
}

pub(super) struct Provider {
    pub(super) userinfo: RwLock<Reply>,
    pub(super) introspection: RwLock<Reply>,
    pub(super) agent_introspection: RwLock<Option<Reply>>,
    pub(super) exchange: RwLock<Reply>,
    pub(super) organization: RwLock<Reply>,
    pub(super) expected_org_token: RwLock<String>,
    pub(super) requests: AtomicUsize,
    pub(super) org_requests: AtomicUsize,
    pub(super) exchange_requests: AtomicUsize,
}

async fn reply_with(provider: &Provider, slot: &RwLock<Reply>) -> Response {
    provider.requests.fetch_add(1, Ordering::SeqCst);
    let reply = slot.read().await.clone();
    if let Some(gate) = reply.gate {
        gate.reached.notify_one();
        gate.release.notified().await;
    }
    (
        reply.status,
        [(header::CONTENT_TYPE, "application/json")],
        reply.body,
    )
        .into_response()
}

async fn userinfo(State(provider): State<Arc<Provider>>) -> Response {
    reply_with(&provider, &provider.userinfo).await
}

async fn introspect(
    State(provider): State<Arc<Provider>>,
    axum::Form(fields): axum::Form<std::collections::HashMap<String, String>>,
) -> Response {
    if fields
        .get("token_type_hint")
        .is_some_and(|hint| hint == "api_key")
    {
        if let Some(reply) = provider.agent_introspection.read().await.clone() {
            return reply_with(&provider, &RwLock::new(reply)).await;
        }
    }
    reply_with(&provider, &provider.introspection).await
}

async fn exchange(State(provider): State<Arc<Provider>>) -> Response {
    provider.exchange_requests.fetch_add(1, Ordering::SeqCst);
    reply_with(&provider, &provider.exchange).await
}

async fn organization(State(provider): State<Arc<Provider>>, headers: HeaderMap) -> Response {
    assert_eq!(
        headers[header::AUTHORIZATION],
        format!("Bearer {}", provider.expected_org_token.read().await)
    );
    provider.org_requests.fetch_add(1, Ordering::SeqCst);
    reply_with(&provider, &provider.organization).await
}

pub(super) struct DeferredFixture {
    pub(super) auth: Arc<AuthState>,
    pub(super) store: Arc<MemoryAuthStore>,
    pub(super) observed_store: Arc<ObservedAuthStore>,
    pub(super) provider: Arc<Provider>,
    server: tokio::task::JoinHandle<()>,
}

impl Drop for DeferredFixture {
    fn drop(&mut self) {
        self.server.abort();
    }
}

impl DeferredFixture {
    pub(super) async fn new() -> Self {
        Self::with_routes(Router::new(), |auth| auth).await
    }

    pub(super) async fn with_routes(
        routes: Router,
        configure: impl FnOnce(Arc<AuthState>) -> Arc<AuthState>,
    ) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let provider = Arc::new(Provider {
            userinfo: RwLock::new(Reply::json(json!({
                "sub": "owner",
                "name": "Owner",
                "permissions": ["cma:*"],
            }))),
            agent_introspection: RwLock::new(None),
            introspection: RwLock::new(Reply::json(json!({
                "active": true,
                "sub": "owner",
                "permissions": ["cma:sandbox:use"],
            }))),
            exchange: RwLock::new(Reply::json(json!({
                "access_token": ROTATED,
                "refresh_token": "fixture-rotated-refresh",
                "expires_in": 3600,
            }))),
            organization: RwLock::new(Reply::json(json!({
                "id": "org",
                "your_role": "admin",
            }))),
            expected_org_token: RwLock::new(INITIAL.into()),
            requests: AtomicUsize::new(0),
            org_requests: AtomicUsize::new(0),
            exchange_requests: AtomicUsize::new(0),
        });
        let router = Router::new()
            .route("/userinfo", get(userinfo))
            .route("/introspect", post(introspect))
            .route("/token", post(exchange))
            .route("/api/v1/orgs/org/authorization", get(organization))
            .with_state(provider.clone())
            .merge(routes);
        let server = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        let store = Arc::new(MemoryAuthStore::default());
        let observed_store = Arc::new(ObservedAuthStore::new(store.clone(), Duration::ZERO));
        let auth = AuthState::with_store(
            crate::http_projection_fixture::PROJECTION,
            AuthMode::Provider {
                base_url: origin.clone(),
                client_id: "fixture-client".into(),
                client_secret: "fixture-secret".into(),
                public_url: "https://cma.example.test".into(),
            },
            None,
            observed_store.clone(),
        )
        .with_agent_key_service(Some("fixture-agent-key-service".into()));
        *auth.metadata.write().await = Some(ProviderMetadata {
            authorization_endpoint: format!("{origin}/authorize"),
            token_endpoint: format!("{origin}/token"),
            userinfo_endpoint: Some(format!("{origin}/userinfo")),
            introspection_endpoint: Some(format!("{origin}/introspect")),
        });
        Self {
            auth: configure(auth),
            store,
            observed_store,
            provider,
            server,
        }
    }

    pub(super) async fn seed(&self) -> SubjectAuthState {
        let state = SubjectAuthState::new(
            SubjectId::new("owner"),
            crate::permissions::capabilities_from_permissions(["cma:*"]),
            Profile::default(),
            Some(DurableSubjectTokens {
                access_token: SecretValue::new(INITIAL.into()),
                refresh_token: Some(SecretValue::new("fixture-refresh".into())),
                expires_at: SystemTime::now() + Duration::from_secs(3600),
            }),
        );
        self.store.put_subject(state.clone()).await.unwrap();
        state
    }

    pub(super) async fn hold_introspection(
        &self,
        status: StatusCode,
        permissions: &[&str],
    ) -> Arc<Gate> {
        let gate = Arc::new(Gate::default());
        let mut reply = Reply::json(json!({
            "active": status == StatusCode::OK,
            "sub": "owner",
            "permissions": permissions,
        }));
        reply.status = status;
        reply.gate = Some(gate.clone());
        *self.provider.introspection.write().await = reply;
        gate
    }

    pub(super) async fn set_introspection(&self, status: StatusCode, permissions: &[&str]) {
        let mut reply = Reply::json(json!({
            "active": status == StatusCode::OK,
            "sub": "owner",
            "permissions": permissions,
        }));
        reply.status = status;
        *self.provider.introspection.write().await = reply;
    }
}

pub(super) fn caller() -> Caller {
    Caller::new(
        SubjectId::new("owner"),
        Authorization::new([Capability::UseOwnSandboxes]),
    )
}

pub(super) fn envelope(
    authorization: AgentAuthorizationRevision,
    owner: AgentOwner,
) -> AgentCommandEnvelope {
    let command = AgentCommand::message("fixture-input");
    AgentCommandEnvelope {
        continuation: None,
        schema_version: AGENT_IO_SCHEMA_VERSION,
        command_id: layer2_core::ids::AgentCommandId("cmd-fixture".into()),
        agent_id: layer2_core::AgentId("agent".into()),
        owner,
        actor: AgentActor::Human {
            subject: caller().subject,
        },
        source: AgentCommandSource {
            kind: AgentSourceKind::Api,
            reference: "cmd-fixture".into(),
        },
        correlation_id: "cmd-fixture".into(),
        request_fingerprint: command.fingerprint().unwrap(),
        authorization,
        command,
    }
}

pub(super) fn advance(state: &mut SubjectAuthState, token: &str) {
    state.revision += 1;
    state.token_generation += 1;
    state.tokens.as_mut().unwrap().access_token = SecretValue::new(token.into());
    state.tokens.as_mut().unwrap().expires_at = SystemTime::now() + Duration::from_secs(3600);
}

pub(super) async fn reached(gate: &Gate) {
    tokio::time::timeout(Duration::from_secs(2), gate.reached.notified())
        .await
        .expect("provider verification should reach gate");
}

pub(super) async fn shared_resources(
    auth: Arc<AuthState>,
) -> (Arc<InMemorySandboxStore>, ResourceAccessService, AgentOwner) {
    let store = Arc::new(InMemorySandboxStore::default());
    let sandbox = test_resources::sandbox("sandbox", "resource-owner");
    store.create_sandbox(sandbox).await.unwrap();
    store
        .create_workspace(test_resources::workspace(
            "workspace",
            "sandbox",
            "resource-owner",
        ))
        .await
        .unwrap();
    store
        .create_worktree(test_resources::worktree(
            "worktree",
            "workspace",
            "sandbox",
            "agent",
            "resource-owner",
        ))
        .await
        .unwrap();
    store
        .create_agent(test_resources::agent(
            "agent",
            "worktree",
            "workspace",
            "sandbox",
            "resource-owner",
            AgentStatus::Starting,
        ))
        .await
        .unwrap();
    let target = ResourceTarget::Sandbox {
        sandbox_id: SandboxId("sandbox".into()),
    };
    let snapshot = store.resource_access_snapshot(&target).await.unwrap();
    store
        .mutate_share(ShareMutation {
            selector: ResourceSelector::Sandbox {
                sandbox_id: SandboxId("sandbox".into()),
            },
            owner: snapshot.scope(&target).unwrap().owner,
            actor: ResourceActor::Human {
                subject: SubjectId::new("resource-owner"),
            },
            key_sha256: command_key_digest("share-fixture").unwrap(),
            change: ShareChange::Create {
                target_org_id: SubjectId::new("org"),
                mode: ShareMode::OrgRoles,
            },
            expected_share_revision: None,
            policy_fence: snapshot.fence(),
            proposed_id: "share-fixture".into(),
            at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    let owner = AgentOwner::Person {
        subject: SubjectId::new("resource-owner"),
    };
    let access = ResourceAccessService::new(store.clone(), auth);
    (store, access, owner)
}
