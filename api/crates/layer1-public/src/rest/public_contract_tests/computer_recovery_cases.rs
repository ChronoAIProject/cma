use super::*;
use crate::rest::agents_tests::request;
use axum::{
    body::to_bytes,
    http::{Method, StatusCode},
};
use layer3_adapter::{BrowserObservation, BrowserState};
use serde_json::Value;
use tower::ServiceExt;

const DESKTOP_REQUIREMENT: &str =
    "Live screen and browser controls require a Desktop Sandbox. Start or switch to a Desktop Sandbox.";

async fn mark_desktop(store: &layer2_core::sandbox::store::InMemorySandboxStore) {
    let id = layer2_core::SandboxId("sbx_route".into());
    let mut sandbox = store.get_sandbox(&id).await.unwrap().unwrap();
    sandbox.profile.content.environment_variables.push(
        layer2_core::profiles::EnvironmentVariable {
            name: "CMA_MACHINE_INCLUDED".into(),
            value: "1".into(),
        },
    );
    let revision = sandbox.revision;
    sandbox.revision += 1;
    store.save_sandbox(revision, sandbox).await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn computer_recovery_desktop_retains_screen_actions_without_advisory() {
    let runtime = Arc::new(runtime::Files::new("browser_control"));
    let mut ready = BrowserObservation::idle(BrowserState::Ready);
    ready.context_id = Some("e9ed9ab9-02a9-4c1e-91f5-7e13ca191b24".into());
    *runtime.browser_reply.lock().unwrap() = ready;
    let (fixture, store) =
        scenario_with_runtime_store("filesystem_recovery_owner", runtime, &"b".repeat(32))
            .await
            .unwrap();
    mark_desktop(&store).await;
    let response = fixture
        .router
        .oneshot(request(
            Method::GET,
            "/api/v1/agents/agt_shared_read/environment?computer_recovery=true",
            fixture.subject.unwrap(),
            None,
            None,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 65536).await.unwrap()).unwrap();
    let plan = &body["recovery"];
    assert_eq!(plan["screen"], "agent_browser");
    assert!(plan.get("desktop_requirement").is_none());
    assert!(plan["actions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|action| action["kind"] == "open_screen"));
}

#[tokio::test(start_paused = true)]
async fn computer_recovery_cold_cache_keeps_pending_observation_and_refresh_hint() {
    let runtime = Arc::new(runtime::Files::new("browser_control"));
    let mut ready = BrowserObservation::idle(BrowserState::Ready);
    ready.context_id = Some("e9ed9ab9-02a9-4c1e-91f5-7e13ca191b24".into());
    *runtime.browser_reply.lock().unwrap() = ready;
    let fixture = scenario_with_runtime("filesystem_recovery_async", runtime)
        .await
        .unwrap();
    let read = || async {
        let response = fixture
            .router
            .clone()
            .oneshot(request(
                Method::GET,
                "/api/v1/agents/agt_shared_read/environment?computer_recovery=true",
                fixture.subject.unwrap(),
                None,
                None,
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        serde_json::from_slice::<Value>(&to_bytes(response.into_body(), 65536).await.unwrap())
            .unwrap()
    };
    let cold = read().await;
    assert_eq!(cold["browser"]["reason"], "observation_pending");
    assert!(!cold["control"]["writable"].as_bool().unwrap());
    assert!(cold["revalidate_at"].is_string());
    assert!(cold["access_revalidate_at"].is_null());
    assert_eq!(cold["recovery"]["screen"], "none");
    assert_eq!(cold["recovery"]["control"], "unavailable");
    assert_eq!(
        cold["recovery"]["permission_revision"],
        cold["policy_revision"]
    );
    assert_eq!(
        cold["recovery"]["runtime_incarnation"],
        cold["runtime_incarnation"]
    );

    tokio::task::yield_now().await;
    let warm = read().await;
    assert_eq!(warm["browser"]["state"], "available");
    assert_eq!(warm["control"]["writable"], true);
    assert_eq!(warm["recovery"]["screen"], "none");
    assert_eq!(warm["recovery"]["desktop_requirement"], DESKTOP_REQUIREMENT);
    assert!(warm["revalidate_at"].is_null());
}

#[tokio::test(start_paused = true)]
async fn computer_recovery_rest_reports_only_the_current_owner_actions() {
    let path = "/api/v1/agents/agt_shared_read/environment?computer_recovery=true";
    for (fixture_name, enabled, owner) in [
        ("filesystem_owner", false, true),
        ("filesystem_recovery_owner", true, true),
        ("filesystem_recovery_viewer", true, false),
    ] {
        let runtime = Arc::new(runtime::Files::new("browser_control"));
        *runtime.browser_reply.lock().unwrap() =
            BrowserObservation::idle(BrowserState::Disconnected);
        let fixture = scenario_with_runtime(fixture_name, runtime).await.unwrap();
        let response = fixture
            .router
            .oneshot(request(
                Method::GET,
                path,
                fixture.subject.unwrap(),
                None,
                None,
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 65536).await.unwrap()).unwrap();
        if !enabled {
            assert!(body.get("recovery").is_none());
            continue;
        }
        let plan = &body["recovery"];
        assert_eq!(plan["schema_revision"], 1, "{body}");
        assert_eq!(plan["screen"], "none");
        assert_eq!(plan["enable"], "unavailable");
        assert_eq!(plan["control"], "unavailable");
        assert_eq!(plan["desktop_requirement"], DESKTOP_REQUIREMENT);
        let actions: Vec<_> = plan["actions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value["kind"].as_str().unwrap())
            .collect();
        assert_eq!(
            actions,
            if owner {
                vec!["manual_review"]
            } else {
                Vec::<&str>::new()
            }
        );
        assert!(!plan.to_string().contains("private-native-id"));
    }
}

use crate::mcp::{agent_platform_tools_router, ComputerRecoveryTools};
use layer2_core::sandbox::{
    agent_access::{AgentAccessError, AgentAccessRequest},
    agent_access_tool::{
        AgentAccessProposal, AgentAccessRequester, AgentAccessToolAdmission,
        AgentAccessToolAuthenticator,
    },
    agent_environment::computer_recovery::{ComputerRecoveryOwnerAuthority, OwnerPermission},
    store::AgentStore,
    AgentCreationOrigin, AgentCreationProvenance,
};
use layer2_core::SubjectId;
use serde_json::json;
use std::time::{Duration, SystemTime};

struct ToolAuthority {
    requester: AgentAccessRequester,
    bearer: String,
    expires_at: SystemTime,
}

#[async_trait::async_trait]
impl AgentAccessToolAuthenticator for ToolAuthority {
    async fn authenticate_setup(&self, bearer: &str) -> Result<(), AgentAccessError> {
        (bearer == self.bearer)
            .then_some(())
            .ok_or(AgentAccessError::Forbidden)
    }
    async fn authenticate(&self, bearer: &str) -> Result<AgentAccessRequester, AgentAccessError> {
        self.authenticate_setup(bearer).await?;
        Ok(self.requester.clone())
    }
}

#[async_trait::async_trait]
impl AgentAccessToolAdmission for ToolAuthority {
    async fn request(
        &self,
        _: AgentAccessRequester,
        _: AgentAccessProposal,
    ) -> Result<AgentAccessRequest, AgentAccessError> {
        panic!("read-only tool reached consent admission")
    }
}

#[async_trait::async_trait]
impl ComputerRecoveryOwnerAuthority for ToolAuthority {
    async fn current_permission(&self, owner: &SubjectId) -> Option<OwnerPermission> {
        (owner == &self.requester.owner).then(|| OwnerPermission {
            revision: "verified owner revision".into(),
            expires_at: self.expires_at,
        })
    }
}

async fn tool(
    router: &axum::Router,
    bearer: &str,
    method: &str,
    params: Value,
) -> (StatusCode, Value) {
    let response = router
        .clone()
        .oneshot(
            axum::http::Request::post("/api/v1/agent-tools")
                .header("authorization", format!("Bearer {bearer}"))
                .header("content-type", "application/json")
                .body(axum::body::Body::from(
                    json!({"jsonrpc":"2.0", "id":1, "method":method, "params":params}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let value =
        serde_json::from_slice(&to_bytes(response.into_body(), 65536).await.unwrap()).unwrap();
    (status, value)
}

#[tokio::test(start_paused = true)]
async fn computer_recovery_tool_is_discovered_and_binds_the_confirmed_runtime_and_conversation() {
    use crate::rest::shared_agent_tests::Authority;
    let runtime = Arc::new(runtime::Files::new("browser_control"));
    *runtime.browser_reply.lock().unwrap() = BrowserObservation::idle(BrowserState::Disconnected);
    let (rest, store) = scenario_with_runtime_store(
        "filesystem_recovery_owner",
        runtime.clone(),
        &"b".repeat(32),
    )
    .await
    .unwrap();
    let mut agent = store
        .get_agent(&AgentId("agt_shared_read".into()))
        .await
        .unwrap()
        .unwrap();
    let sandbox = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    let binding = sandbox.runtime.unwrap();
    let revision = agent.revision;
    agent.conversation.runtime_generation = binding.provision_generation;
    agent.revision += 1;
    store.save_agent(revision, agent.clone()).await.unwrap();

    let owner = agent.owner.clone();
    let requester = AgentAccessRequester {
        agent_id: agent.id.clone(),
        owner: owner.clone(),
        sandbox_id: sandbox.id.clone(),
        conversation: agent.conversation.conversation_id.clone().unwrap(),
        runtime: binding,
        creation: AgentCreationProvenance {
            schema_version: 1,
            agent_id: agent.id,
            agent_created_at: agent.created_at,
            sandbox_id: sandbox.id,
            sandbox_created_at: sandbox.created_at,
            workspace_id: agent.workspace_id,
            worktree_id: agent.worktree_id,
            owner: ResourceOwner::Person { subject: owner },
            creation_origin: AgentCreationOrigin::Manual,
            created_by: None,
            provisioning_origin: agent.origin,
            creation_fingerprint: agent.creation_fingerprint,
        },
    };
    let policy = serde_json::from_value(json!({
        "mode":"all","accounts":[],"capabilities":["desktop_enable"]
    }))
    .unwrap();
    let service = AgentFileService::new(
        Arc::new(ResourceAccessService::new(
            store.clone(),
            Arc::new(Authority(std::sync::Mutex::new(Reply::Member))),
        )),
        runtime,
    )
    .with_task_experience(Arc::new(policy))
    .with_computer_recovery(true, false);
    let bearer = format!("cma_at_{}", "a".repeat(64));
    let expires_at = SystemTime::now() + Duration::from_secs(60);
    let router = |requester, enabled: bool| {
        let auth = Arc::new(ToolAuthority {
            requester,
            bearer: bearer.clone(),
            expires_at,
        });
        agent_platform_tools_router(
            auth.clone(),
            auth.clone(),
            None,
            None,
            "",
            enabled.then(|| ComputerRecoveryTools {
                service: service.clone(),
                owner_authority: auth,
            }),
        )
    };
    let app = router(requester.clone(), true);
    let (_, listed) = tool(&app, &bearer, "tools/list", json!({})).await;
    assert!(listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|value| {
            value["name"] == "describe_computer_recovery"
                && value["annotations"]["readOnlyHint"] == true
        }));
    let (_, disabled) = tool(
        &router(requester.clone(), false),
        &bearer,
        "tools/list",
        json!({}),
    )
    .await;
    assert!(!disabled.to_string().contains("describe_computer_recovery"));

    let params = |arguments| json!({"name":"describe_computer_recovery","arguments":arguments});
    let (_, response) = tool(&app, &bearer, "tools/call", params(json!({}))).await;
    assert_eq!(response["result"]["isError"], false, "{response}");
    let plan = &response["result"]["structuredContent"];
    let observed = rest
        .router
        .clone()
        .oneshot(request(
            Method::GET,
            "/api/v1/agents/agt_shared_read/environment?computer_recovery=true",
            rest.subject.unwrap(),
            None,
            None,
        ))
        .await
        .unwrap();
    let observed: Value =
        serde_json::from_slice(&to_bytes(observed.into_body(), 65536).await.unwrap()).unwrap();
    assert_eq!(plan["actions"], observed["recovery"]["actions"]);
    assert_eq!(plan["desktop_requirement"], DESKTOP_REQUIREMENT);
    assert_eq!(
        plan["desktop_requirement"],
        observed["recovery"]["desktop_requirement"]
    );
    let text = response["result"]["content"][0]["text"].as_str().unwrap();
    assert_eq!(text.matches(DESKTOP_REQUIREMENT).count(), 1);
    assert!(!text.contains("Enable browser"));
    assert!(!plan.to_string().contains("Enable browser"));
    mark_desktop(&store).await;
    let (_, desktop) = tool(&app, &bearer, "tools/call", params(json!({}))).await;
    assert_eq!(desktop["result"]["isError"], false);
    assert!(desktop["result"]["structuredContent"]
        .get("desktop_requirement")
        .is_none());
    let desktop_text = desktop["result"]["content"][0]["text"].as_str().unwrap();
    assert!(!desktop_text.contains(DESKTOP_REQUIREMENT));
    assert!(desktop_text.contains("Original conversation"));
    let (_, forged) = tool(
        &app,
        &bearer,
        "tools/call",
        params(json!({"agent_id":"foreign"})),
    )
    .await;
    assert_eq!(forged["error"]["code"], -32602);
    let mut stale = requester;
    stale.runtime.provision_generation = Some(99);
    let (_, rejected) = tool(
        &router(stale, true),
        &bearer,
        "tools/call",
        params(json!({})),
    )
    .await;
    assert_eq!(rejected["result"]["isError"], true);
    assert!(rejected["result"].get("structuredContent").is_none());
}
