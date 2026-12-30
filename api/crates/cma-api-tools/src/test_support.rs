//! Synthetic MCP capability fixtures shared by public route tests.

use axum::{
    body::{to_bytes, Body},
    http::{header, Request as HttpRequest},
    response::Response,
};
use layer2_core::sandbox::agent_access::{AgentAccessError, AgentAccessRequest, AgentAccessStatus};
use layer2_core::sandbox::agent_access_tool::{
    AgentAccessProposal, AgentAccessRequester, AgentAccessToolAdmission,
    AgentAccessToolAuthenticator,
};
use layer2_core::sandbox::{
    AgentCreationOrigin, AgentCreationProvenance, AgentOrigin, RuntimeBinding,
};
use layer2_core::{AgentId, SandboxId, SubjectId, WorkspaceId, WorktreeId};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc, Mutex,
};

const VERSION: &str = "2025-06-18";
const BODY_LIMIT: usize = 7 * 1024 * 1024;

pub struct Stub {
    pub(crate) bearer: String,
    pub confirmed: AtomicBool,
    pub(crate) setup: AtomicUsize,
    pub(crate) calls: AtomicUsize,
    pub(crate) catalog: AtomicBool,
    pub(crate) searches: AtomicUsize,
    pub proposals: Mutex<Vec<(AgentAccessRequester, AgentAccessProposal)>>,
    pub(crate) failure: Mutex<Option<AgentAccessError>>,
    pub(crate) returned: Mutex<Option<AgentAccessRequest>>,
}
impl Stub {
    pub fn new(confirmed: bool) -> Arc<Self> {
        Arc::new(Self {
            bearer: format!(
                "cma_at_{}",
                uuid::Uuid::new_v4().simple().to_string().repeat(2)
            ),
            confirmed: AtomicBool::new(confirmed),
            setup: AtomicUsize::new(0),
            calls: AtomicUsize::new(0),
            catalog: AtomicBool::new(false),
            searches: AtomicUsize::new(0),
            proposals: Mutex::new(vec![]),
            failure: Mutex::new(None),
            returned: Mutex::new(None),
        })
    }
}

#[async_trait::async_trait]
impl AgentAccessToolAuthenticator for Stub {
    async fn authenticate_setup(&self, capability: &str) -> Result<(), AgentAccessError> {
        self.setup.fetch_add(1, Ordering::SeqCst);
        (capability == self.bearer)
            .then_some(())
            .ok_or(AgentAccessError::Forbidden)
    }
    async fn authenticate(
        &self,
        capability: &str,
    ) -> Result<AgentAccessRequester, AgentAccessError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        (capability == self.bearer && self.confirmed.load(Ordering::SeqCst))
            .then(requester)
            .ok_or(AgentAccessError::Forbidden)
    }
}
#[async_trait::async_trait]
impl AgentAccessToolAdmission for Stub {
    fn supports_catalog_lookup(&self) -> bool {
        self.catalog.load(Ordering::SeqCst)
    }

    async fn search_catalog(
        &self,
        identity: AgentAccessRequester,
        lookup: layer2_core::sandbox::agent_access_catalog::CatalogLookup,
    ) -> Result<layer2_core::sandbox::agent_access_catalog::CatalogSearch, AgentAccessError> {
        use layer2_core::sandbox::agent_access_catalog::{RequestableCatalog, RequestableService};

        assert_eq!(identity, requester());
        self.searches.fetch_add(1, Ordering::SeqCst);
        RequestableCatalog::new(vec![RequestableService {
            catalog_id: "catalog-notes".into(),
            slug: "notes".into(),
            name: "Notes".into(),
            approval_fingerprint: "a".repeat(64),
        }])?
        .lookup(&lookup, &[])
    }

    async fn request(
        &self,
        identity: AgentAccessRequester,
        proposal: AgentAccessProposal,
    ) -> Result<AgentAccessRequest, AgentAccessError> {
        if let Some(error) = self.failure.lock().unwrap().clone() {
            return Err(error);
        }
        self.proposals
            .lock()
            .unwrap()
            .push((identity.clone(), proposal.clone()));
        if let Some(value) = self.returned.lock().unwrap().clone() {
            return Ok(value);
        }
        Ok(AgentAccessRequest {
            retry_of: proposal.retry_of,
            id: "access-request-one".into(),
            agent_id: identity.agent_id,
            status: AgentAccessStatus::Pending,
            services: proposal.services,
            reason: proposal.reason,
            conversation_sequence: None,
            error: None,
            github_approval: None,
        })
    }
}

#[allow(dead_code)]
pub(crate) fn requester() -> AgentAccessRequester {
    let agent_id = AgentId("agt_access".into());
    let sandbox_id = SandboxId("sbx_access".into());
    let owner = SubjectId("owner".into());
    AgentAccessRequester {
        agent_id: agent_id.clone(),
        sandbox_id: sandbox_id.clone(),
        owner: owner.clone(),
        conversation: "original-native-conversation".into(),
        runtime: RuntimeBinding {
            runtime_id: "runtime-one".into(),
            runtime_version: "pinned-image".into(),
            provision_generation: Some(1),
            boot_id: Some("a".repeat(32)),
            bound_at: "2026-10-13T00:00:00Z".into(),
        },
        creation: AgentCreationProvenance {
            schema_version: 1,
            agent_id,
            agent_created_at: "2026-10-13T00:00:00Z".into(),
            sandbox_id,
            sandbox_created_at: "2026-10-13T00:00:00Z".into(),
            workspace_id: WorkspaceId("wks_access".into()),
            worktree_id: WorktreeId("wkt_access".into()),
            owner: layer2_core::resource_access::ResourceOwner::Person { subject: owner },
            creation_origin: AgentCreationOrigin::Manual,
            created_by: None,
            provisioning_origin: AgentOrigin::Manual,
            creation_fingerprint: "c".repeat(64),
        },
    }
}
pub fn rpc(method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0","id":7,"method":method,"params":params})
}
pub fn request(stub: &Stub, value: &Value) -> HttpRequest<Body> {
    HttpRequest::post("/api/v1/agent-tools")
        .header(header::AUTHORIZATION, format!("Bearer {}", stub.bearer))
        .header(header::CONTENT_TYPE, "application/json")
        .header("mcp-protocol-version", VERSION)
        .body(Body::from(value.to_string()))
        .unwrap()
}
pub async fn body(response: Response) -> Value {
    serde_json::from_slice(&to_bytes(response.into_body(), BODY_LIMIT).await.unwrap()).unwrap()
}
