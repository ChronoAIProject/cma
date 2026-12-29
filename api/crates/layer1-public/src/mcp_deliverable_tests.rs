use crate::mcp::agent_delivery_tools_router;
use crate::rest::agents_tests;
use axum::{
    body::Body,
    http::{Request, StatusCode},
    Router,
};
use layer2_core::resource_access::*;
use layer2_core::sandbox::agent_access::{AgentAccessError, AgentAccessRequest};
use layer2_core::sandbox::agent_access_tool::{
    AgentAccessProposal, AgentAccessRequester, AgentAccessToolAdmission,
    AgentAccessToolAuthenticator,
};
use layer2_core::sandbox::agent_artifacts::{AgentArtifactService, PublishAgentArtifact};
use layer2_core::sandbox::answer_deliverables::AnswerDeliverableService;
use layer2_core::sandbox::{AgentCreationOrigin, AgentCreationProvenance};
use layer2_core::SubjectId;
use layer2_core::{Authorization, Caller, Capability};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc,
};
use tower::ServiceExt;

struct Organizations;
#[async_trait::async_trait]
impl OrganizationAuthority for Organizations {
    async fn organization_context(
        &self,
        _: &Caller,
        _: &str,
        _: &SubjectId,
    ) -> Result<CallerContext, MembershipError> {
        panic!("personal artifacts require no organization lookup")
    }
    async fn organization_choices(
        &self,
        _: &Caller,
        _: &str,
    ) -> Result<Vec<OrganizationChoice>, MembershipError> {
        Ok(vec![])
    }
}

const CAPABILITY: &str = concat!(
    "cma_at_",
    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
);

#[derive(Default)]
struct Proposals(AtomicUsize);

#[async_trait::async_trait]
impl AgentAccessToolAdmission for Proposals {
    async fn request(
        &self,
        _: AgentAccessRequester,
        _: AgentAccessProposal,
    ) -> Result<AgentAccessRequest, AgentAccessError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(AgentAccessError::Forbidden)
    }
}

fn rpc(method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0","id":7,"method":method,"params":params})
}

fn request(command: &Value) -> Request<Body> {
    Request::post("/api/v1/agent-tools")
        .header("authorization", format!("Bearer {CAPABILITY}"))
        .header("content-type", "application/json")
        .header("mcp-protocol-version", "2025-06-18")
        .body(Body::from(command.to_string()))
        .unwrap()
}

async fn tool_response(app: &Router, command: &Value) -> Value {
    agents_tests::json_response(app, request(command)).await.1
}

struct DeliveryAuth {
    confirmed: Arc<AtomicBool>,
    requester: AgentAccessRequester,
}
#[async_trait::async_trait]
impl AgentAccessToolAuthenticator for DeliveryAuth {
    async fn authenticate_setup(&self, capability: &str) -> Result<(), AgentAccessError> {
        (capability == CAPABILITY)
            .then_some(())
            .ok_or(AgentAccessError::Forbidden)
    }
    async fn authenticate(
        &self,
        capability: &str,
    ) -> Result<AgentAccessRequester, AgentAccessError> {
        self.authenticate_setup(capability).await?;
        self.confirmed
            .load(Ordering::SeqCst)
            .then(|| self.requester.clone())
            .ok_or(AgentAccessError::Forbidden)
    }
}

struct RevokingAuth {
    auth: Arc<DeliveryAuth>,
    calls: AtomicUsize,
}
#[async_trait::async_trait]
impl AgentAccessToolAuthenticator for RevokingAuth {
    async fn authenticate_setup(&self, capability: &str) -> Result<(), AgentAccessError> {
        self.auth.authenticate_setup(capability).await
    }
    async fn authenticate(
        &self,
        capability: &str,
    ) -> Result<AgentAccessRequester, AgentAccessError> {
        if self.calls.fetch_add(1, Ordering::SeqCst) >= 2 {
            self.auth.confirmed.store(false, Ordering::SeqCst);
        }
        self.auth.authenticate(capability).await
    }
}

#[tokio::test]
async fn confirmed_runtime_describes_only_its_authorized_deliverable_and_loses_access_after_revocation(
) {
    let fixture = agents_tests::fixture().await;
    let agent = agents_tests::insert_agent(
        &fixture.store,
        agents_tests::seeded_agent(
            "agt_delivery",
            layer2_core::sandbox::AgentStatus::Ready,
            2,
            None,
        ),
        vec![],
    )
    .await;
    let caller = Caller::new(
        agent.owner.clone(),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    let lineage = fixture.reads().lineage(&caller, &agent.id).await.unwrap();
    let access = Arc::new(ResourceAccessService::new(
        fixture.store.clone(),
        Arc::new(Organizations),
    ));
    let artifacts = AgentArtifactService::new(fixture.store.clone(), access);
    let published = artifacts
        .publish(
            &caller,
            None,
            None,
            &agent.id,
            "result",
            PublishAgentArtifact {
                name: "result.txt".into(),
                media_type: "text/plain".into(),
                content_base64: "YWJj".into(),
            },
        )
        .await
        .unwrap();
    let service = AnswerDeliverableService::new(fixture.reads(), artifacts);
    let proposals = Arc::new(Proposals::default());
    let confirmed = Arc::new(AtomicBool::new(true));
    let auth = Arc::new(DeliveryAuth {
        confirmed: confirmed.clone(),
        requester: AgentAccessRequester {
            agent_id: agent.id.clone(),
            owner: agent.owner.clone(),
            sandbox_id: agent.sandbox_id.clone(),
            conversation: agent.conversation.conversation_id.clone().unwrap(),
            runtime: lineage.sandbox.runtime.clone().unwrap(),
            creation: AgentCreationProvenance {
                schema_version: 1,
                agent_id: agent.id.clone(),
                agent_created_at: agent.created_at.clone(),
                sandbox_id: agent.sandbox_id.clone(),
                sandbox_created_at: lineage.sandbox.created_at,
                workspace_id: agent.workspace_id.clone(),
                worktree_id: agent.worktree_id.clone(),
                owner: ResourceOwner::Person {
                    subject: agent.owner.clone(),
                },
                creation_origin: AgentCreationOrigin::Manual,
                created_by: None,
                provisioning_origin: agent.origin,
                creation_fingerprint: agent.creation_fingerprint,
            },
        },
    });
    let app = agent_delivery_tools_router(
        auth.clone(),
        proposals.clone(),
        None,
        Some(service.clone()),
        "https://cma.example",
    );
    let command = rpc(
        "tools/call",
        json!({"name":"describe_deliverable","arguments":{"kind":"agent_artifact","id":published.id}}),
    );
    let response = tool_response(&app, &command).await;
    assert_eq!(response["result"]["isError"], false, "{response}");
    assert_eq!(
        response["result"]["structuredContent"]["reference"]["sha256"],
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        response["result"]["structuredContent"]["reference"]["agent_id"],
        "agt_delivery"
    );
    assert!(response["result"]["structuredContent"]["marker"]
        .as_str()
        .unwrap()
        .starts_with("<!--cma-deliverable:v1:"));
    let invalid = rpc(
        "tools/call",
        json!({"name":"describe_deliverable","arguments":{"kind":"document","id":format!("doc_{}", "a".repeat(32)),"revision":1}}),
    );
    let denied = tool_response(&app, &invalid).await;
    assert_eq!(denied["result"]["isError"], true);
    assert_eq!(
        denied["result"]["structuredContent"]["error"],
        json!({"code":"invalid_resource", "retryable":false})
    );
    let missing = rpc(
        "tools/call",
        json!({"name":"describe_deliverable","arguments":{"kind":"agent_artifact","id":format!("art_{}", "a".repeat(64))}}),
    );
    let missing = tool_response(&app, &missing).await;
    assert_eq!(missing["result"]["isError"], true);
    assert_eq!(
        missing["result"]["structuredContent"]["error"],
        json!({"code":"not_accessible", "retryable":false})
    );
    assert!(missing["result"]["structuredContent"]
        .get("marker")
        .is_none());
    for old_conversation in [false, true] {
        let mut stale = auth.requester.clone();
        if old_conversation {
            stale.conversation.push_str("-previous");
        } else {
            stale.runtime.provision_generation = Some(99);
        }
        let stale_app = agent_delivery_tools_router(
            Arc::new(DeliveryAuth {
                confirmed: confirmed.clone(),
                requester: stale,
            }),
            proposals.clone(),
            None,
            Some(service.clone()),
            "https://cma.example",
        );
        let stale = tool_response(&stale_app, &command).await;
        assert_eq!(stale["result"], missing["result"]);
    }
    let unconfigured = rpc(
        "tools/call",
        json!({"name":"describe_deliverable","arguments":{"kind":"live_file","path":"report.json"}}),
    );
    let unconfigured = tool_response(&app, &unconfigured).await;
    assert_eq!(unconfigured["result"]["isError"], true);
    assert_eq!(
        unconfigured["result"]["structuredContent"]["error"],
        json!({"code":"verification_unavailable", "retryable":false})
    );
    for arguments in [
        json!({"kind":"live_file","path":1}),
        json!({"kind":"live_file"}),
        json!({"kind":"unsupported_fixture_kind"}),
    ] {
        let malformed = rpc(
            "tools/call",
            json!({"name":"describe_deliverable","arguments":arguments}),
        );
        let malformed = tool_response(&app, &malformed).await;
        assert_eq!(malformed["result"], denied["result"]);
        assert!(malformed.get("error").is_none());
    }
    let revoked_app = agent_delivery_tools_router(
        Arc::new(RevokingAuth {
            auth,
            calls: AtomicUsize::new(0),
        }),
        proposals.clone(),
        None,
        Some(service),
        "https://cma.example",
    );
    let revoked = tool_response(&revoked_app, &command).await;
    assert_eq!(revoked["result"], missing["result"]);
    assert_eq!(
        app.oneshot(request(&command)).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(proposals.0.load(Ordering::SeqCst), 0);
}
