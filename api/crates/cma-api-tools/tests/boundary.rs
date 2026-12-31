use std::sync::Arc;

use axum::{
    body::{to_bytes, Body},
    http::{header, Request},
    response::Response,
    Router,
};
use cma_api_tools::{a2a, mcp, ProblemRenderer};
#[path = "../src/test_problems.rs"]
mod problem_renderer;
use layer2_core::sandbox::{
    agent_access::{AgentAccessError, AgentAccessRequest},
    agent_access_tool::{
        AgentAccessProposal, AgentAccessRequester, AgentAccessToolAdmission,
        AgentAccessToolAuthenticator,
    },
};
use problem_renderer::PROBLEMS;
use serde_json::{json, Value};
use tower::ServiceExt;

#[derive(Default)]
struct Setup {
    expected_capability: Option<String>,
    setup_error: Option<AgentAccessError>,
    supports_catalog: bool,
}

#[async_trait::async_trait]
impl AgentAccessToolAuthenticator for Setup {
    async fn authenticate_setup(&self, capability: &str) -> Result<(), AgentAccessError> {
        if let Some(expected) = &self.expected_capability {
            assert_eq!(capability, expected);
        }
        self.setup_error.clone().map_or(Ok(()), Err)
    }

    async fn authenticate(&self, _: &str) -> Result<AgentAccessRequester, AgentAccessError> {
        Err(AgentAccessError::Forbidden)
    }
}

#[tokio::test]
async fn capability_authentication_preserves_temporary_and_account_standing_refusals() {
    let ping = br#"{"jsonrpc":"2.0","id":8,"method":"ping"}"#;
    for (error, status, content_type, body) in [
        (
            AgentAccessError::Unavailable,
            503,
            "application/json",
            json!({"error":"Agent access service is temporarily unavailable"}),
        ),
        (
            AgentAccessError::AccountDeletionInProgress,
            403,
            "application/problem+json",
            json!({
                "type":"https://spec.chrono-ai.fun/cma/1.0/problems/account-deletion-in-progress",
                "title":"account deletion in progress",
                "status":403,
                "detail":"Account deletion is in progress.",
                "code":"account_deletion_in_progress"
            }),
        ),
    ] {
        let router = mcp::agent_access_router(
            PROBLEMS,
            Arc::new(Setup {
                setup_error: Some(error),
                ..Default::default()
            }),
            Arc::new(Setup::default()),
        );
        let response = request_with_suffix(&router, ping.to_vec(), &"a".repeat(64)).await;
        assert_eq!(response.status(), status);
        assert_eq!(response.headers()["content-type"], content_type);
        assert!(!response.headers().contains_key("www-authenticate"));
        assert_eq!(
            response.headers().contains_key("x-request-id"),
            status == 503
        );
        assert_eq!(json_body(response).await, body);
    }
}

#[async_trait::async_trait]
impl AgentAccessToolAdmission for Setup {
    fn supports_catalog_lookup(&self) -> bool {
        self.supports_catalog
    }

    async fn request(
        &self,
        _: AgentAccessRequester,
        _: AgentAccessProposal,
    ) -> Result<AgentAccessRequest, AgentAccessError> {
        panic!("this fixture never admits tool calls")
    }
}

#[tokio::test]
async fn discovery_appends_the_catalog_only_when_supported() {
    let request = br#"{"jsonrpc":"2.0","id":7,"method":"tools/list","params":{}}"#;
    for (supports_catalog, expected) in [
        (false, vec!["agent_key_scope_revision"]),
        (
            true,
            vec!["agent_key_scope_revision", "service_catalog_search"],
        ),
    ] {
        let router = mcp::agent_access_router(
            PROBLEMS,
            Arc::new(Setup::default()),
            Arc::new(Setup {
                supports_catalog,
                ..Default::default()
            }),
        );
        let response = request_with_suffix(&router, request.to_vec(), &"a".repeat(64)).await;
        assert_eq!(response.status(), 200);
        let body = json_body(response).await;
        let names: Vec<_> = body["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, expected);
    }
}

#[tokio::test]
async fn setup_rpc_preserves_notifications_and_list_refusals() {
    let router = mcp::agent_access_router(
        PROBLEMS,
        Arc::new(Setup::default()),
        Arc::new(Setup::default()),
    );
    for (request, status, response_body) in [
        (
            json!({"jsonrpc":"2.0","method":"notifications/initialized","params":{}}),
            202,
            None,
        ),
        (
            json!({"jsonrpc":"2.0","id":7,"method":"notifications/initialized","params":{}}),
            200,
            Some(
                json!({"jsonrpc":"2.0","id":7,"error":{"code":-32600,"message":"Invalid notification"}}),
            ),
        ),
        (
            json!({"jsonrpc":"2.0","id":8,"method":"tools/list","params":{"cursor":null}}),
            200,
            Some(
                json!({"jsonrpc":"2.0","id":8,"error":{"code":-32602,"message":"This tool list has no continuation cursor"}}),
            ),
        ),
    ] {
        let response = request_with_suffix(
            &router,
            serde_json::to_vec(&request).unwrap(),
            &"a".repeat(64),
        )
        .await;
        assert_eq!(response.status(), status);
        match response_body {
            Some(expected) => assert_eq!(json_body(response).await, expected),
            None => assert!(to_bytes(response.into_body(), 4096)
                .await
                .unwrap()
                .is_empty()),
        }
    }
}

async fn tool_request(router: &Router, mut body: Vec<u8>, bytes: usize) -> Response {
    assert!(body.len() <= bytes);
    body.resize(bytes, b' ');
    request_with_suffix(router, body, &"a".repeat(64)).await
}

async fn request_with_suffix(router: &Router, body: Vec<u8>, suffix: &str) -> Response {
    let bearer = format!("Bearer cma_at_{suffix}");
    router
        .clone()
        .oneshot(
            Request::post("/api/v1/agent-tools")
                .header(header::AUTHORIZATION, bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap()
}

async fn json_body(response: Response) -> Value {
    serde_json::from_slice(&to_bytes(response.into_body(), 64 * 1024).await.unwrap()).unwrap()
}

#[tokio::test]
async fn document_request_limits_are_exact() {
    let router = mcp::agent_access_router(
        PROBLEMS,
        Arc::new(Setup::default()),
        Arc::new(Setup::default()),
    );
    let command = || {
        br#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"publish_document","arguments":{}}}"#.to_vec()
    };
    let limit = tool_request(&router, command(), 6_307_840).await;
    assert_eq!(limit.status(), 401);
    assert_eq!(limit.headers()["www-authenticate"], "Bearer");
    assert_eq!(
        json_body(limit).await,
        json!({"error":"Agent access capability is not valid"})
    );
    let overflow = tool_request(&router, command(), 6_307_841).await;
    assert_eq!(overflow.status(), 413);
    assert_eq!(
        json_body(overflow).await,
        json!({"error":"MCP request body is too large"})
    );
}

#[tokio::test]
async fn envelope_size_precedes_frame_refusal() {
    let router = mcp::agent_access_router(
        PROBLEMS,
        Arc::new(Setup::default()),
        Arc::new(Setup::default()),
    );
    let ping = br#"{"jsonrpc":"2.0","id":7,"method":"ping"}"#;
    let accepted = tool_request(&router, ping.to_vec(), 16_384).await;
    assert_eq!(accepted.status(), 200);
    assert_eq!(accepted.headers()["mcp-protocol-version"], "2025-06-18");
    assert_eq!(
        json_body(accepted).await,
        json!({"jsonrpc":"2.0","id":7,"result":{}})
    );

    let invalid = br#"{"jsonrpc":"1.0","id":7,"method":"ping"}"#;
    let oversized = tool_request(&router, invalid.to_vec(), 16_385).await;
    assert_eq!(oversized.status(), 413);
    assert_eq!(
        json_body(oversized).await,
        json!({"error":"MCP request body is too large"})
    );
    let invalid = tool_request(&router, invalid.to_vec(), 16_384).await;
    assert_eq!(invalid.status(), 200);
    assert_eq!(
        json_body(invalid).await,
        json!({
            "jsonrpc":"2.0","id":null,
            "error":{"code":-32600,"message":"Invalid JSON-RPC request"}
        })
    );
}

#[tokio::test]
async fn only_document_tool_calls_can_use_a_larger_envelope() {
    let router = mcp::agent_access_router(
        PROBLEMS,
        Arc::new(Setup::default()),
        Arc::new(Setup::default()),
    );
    for (method, tool, status, body) in [
        (
            "tools/call",
            "publish_document",
            401,
            json!({"error":"Agent access capability is not valid"}),
        ),
        (
            "tools/call",
            "update_document",
            401,
            json!({"error":"Agent access capability is not valid"}),
        ),
        (
            "tools/call",
            "describe_deliverable",
            413,
            json!({"error":"MCP request body is too large"}),
        ),
        (
            "ping",
            "publish_document",
            413,
            json!({"error":"MCP request body is too large"}),
        ),
    ] {
        let request = json!({"jsonrpc":"2.0","id":7,"method":method,"params":{"name":tool}});
        let response = tool_request(&router, serde_json::to_vec(&request).unwrap(), 16_385).await;
        assert_eq!(response.status(), status);
        assert_eq!(json_body(response).await, body);
    }
}

#[tokio::test]
async fn tools_authenticate_before_charging_the_capability_window() {
    let router = mcp::agent_access_router(
        PROBLEMS,
        Arc::new(Setup::default()),
        Arc::new(Setup::default()),
    );
    let suffix = "a".repeat(64);
    let command = br#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"agent_key_scope_revision"}}"#;
    for _ in 0..61 {
        let response = request_with_suffix(&router, command.to_vec(), &suffix).await;
        assert_eq!(response.status(), 401);
        assert_eq!(response.headers()["www-authenticate"], "Bearer");
        assert_eq!(
            json_body(response).await,
            json!({"error":"Agent access capability is not valid"})
        );
    }
    let ping = br#"{"jsonrpc":"2.0","id":8,"method":"ping"}"#;
    let response = request_with_suffix(&router, ping.to_vec(), &suffix).await;
    assert_eq!(response.status(), 200);
    assert_eq!(
        json_body(response).await,
        json!({"jsonrpc":"2.0","id":8,"result":{}})
    );
}

#[tokio::test]
async fn rpc_ids_and_initialize_arguments_keep_their_exact_limits() {
    let router = mcp::agent_access_router(
        PROBLEMS,
        Arc::new(Setup::default()),
        Arc::new(Setup::default()),
    );
    for id in [
        json!(null),
        json!(1.5),
        json!("x".repeat(129)),
        json!("x\u{009f}"),
    ] {
        let request = json!({"jsonrpc":"2.0","id":id,"method":"ping"});
        let response = request_with_suffix(
            &router,
            serde_json::to_vec(&request).unwrap(),
            &"a".repeat(64),
        )
        .await;
        assert_eq!(response.status(), 200);
        assert_eq!(
            json_body(response).await,
            json!({
                "jsonrpc":"2.0","id":null,"error":{"code":-32600,"message":"Invalid JSON-RPC request"}
            })
        );
    }
    let id = "x".repeat(128);
    let request = json!({"jsonrpc":"2.0","id":id,"method":"ping"});
    let response = request_with_suffix(
        &router,
        serde_json::to_vec(&request).unwrap(),
        &"a".repeat(64),
    )
    .await;
    assert_eq!(
        json_body(response).await,
        json!({"jsonrpc":"2.0","id":id,"result":{}})
    );

    for (version, name) in [(32, 128), (33, 128), (32, 129), (0, 128), (32, 0)] {
        let request = json!({
            "jsonrpc":"2.0","id":7,"method":"initialize",
            "params":{"protocolVersion":"v".repeat(version),"capabilities":{},"clientInfo":{"name":"n".repeat(name)}}
        });
        let response = request_with_suffix(
            &router,
            serde_json::to_vec(&request).unwrap(),
            &"a".repeat(64),
        )
        .await;
        assert_eq!(response.status(), 200);
        let body = json_body(response).await;
        if (version, name) == (32, 128) {
            assert_eq!(body["result"]["protocolVersion"], "2025-06-18");
            assert_eq!(body["id"], 7);
        } else {
            assert_eq!(
                body,
                json!({
                    "jsonrpc":"2.0","id":7,"error":{"code":-32602,"message":"Invalid initialize parameters"}
                })
            );
        }
    }
}

#[tokio::test]
async fn a2a_discovery_and_refusal_keep_their_public_format() {
    let router = a2a::router("https://cma.example///", PROBLEMS);
    let card = router
        .clone()
        .oneshot(
            Request::get("/.well-known/agent-card.json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(card.status(), 200);
    assert_eq!(card.headers()["cache-control"], "no-store");
    let card = json_body(card).await;
    assert_eq!(card["url"], "https://cma.example");
    assert_eq!(card["provider_contract"]["responses"], "/api/v2/responses");
    assert_eq!(
        card["authentication"]["schemes"],
        json!(["bearer-agent-key"])
    );
    assert_eq!(
        card,
        json!({
            "name": "CMA Codex provider",
            "version": env!("CARGO_PKG_VERSION"),
            "url": "https://cma.example",
            "capabilities": {
                "streaming": true, "activity_items": true, "client_tools": false,
                "cancel": true, "rich_input": false
            },
            "provider_contract": {
                "binding": "/api/v1/cmaeg/bindings/{binding_id}",
                "conversation": "/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}",
                "responses": "/api/v2/responses"
            },
            "authentication": { "schemes": ["bearer-agent-key"] }
        })
    );

    let refusal = router
        .oneshot(Request::post("/api/v1/a2a").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(refusal.status(), 501);
    assert_eq!(refusal.headers()["cache-control"], "no-store");
    assert_eq!(
        refusal.headers()["content-type"],
        "application/problem+json"
    );
    assert_eq!(
        json_body(refusal).await,
        json!({
            "type":"https://spec.chrono-ai.fun/cma/1.0/problems/interface-not-available",
            "title":"interface not available",
            "status":501,
            "detail":"The a2a interface is not yet available.",
            "code":"interface_not_available",
            "interface":"a2a"
        })
    );
}

#[tokio::test]
async fn capability_rejects_noncanonical_hex() {
    let router = mcp::agent_access_router(
        PROBLEMS,
        Arc::new(Setup::default()),
        Arc::new(Setup::default()),
    );
    let ping = br#"{"jsonrpc":"2.0","id":8,"method":"ping"}"#;
    for suffix in [
        "f".repeat(63),
        "F".repeat(64),
        "g".repeat(64),
        "f".repeat(65),
    ] {
        let response = request_with_suffix(&router, ping.to_vec(), &suffix).await;
        assert_eq!(response.status(), 401);
        assert_eq!(response.headers()["www-authenticate"], "Bearer");
        assert_eq!(
            json_body(response).await,
            json!({"error":"Agent access capability is not valid"})
        );
    }
    let response = request_with_suffix(&router, ping.to_vec(), &"f".repeat(64)).await;
    assert_eq!(response.status(), 200);
    assert_eq!(
        json_body(response).await,
        json!({"jsonrpc":"2.0","id":8,"result":{}})
    );
}

#[tokio::test]
async fn headers_preserve_refusal_order_and_the_original_capability() {
    let capability = format!("cma_at_{}", "0123456789abcdef".repeat(4));
    let bearer = format!("Bearer {capability}");
    let router = mcp::agent_access_router(
        PROBLEMS,
        Arc::new(Setup {
            expected_capability: Some(capability),
            ..Default::default()
        }),
        Arc::new(Setup::default()),
    );

    let request = Request::post("/api/v1/agent-tools")
        .header(header::CONTENT_TYPE, "text/plain")
        .header(header::ORIGIN, "https://example.com")
        .header("mcp-protocol-version", "unknown")
        .body(Body::empty())
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), 403);
    assert_eq!(
        json_body(response).await,
        json!({"error":"Browser origins are not accepted"})
    );

    let request = Request::post("/api/v1/agent-tools")
        .header("mcp-protocol-version", "2025-06-18")
        .header("mcp-protocol-version", "2025-06-18")
        .header(header::CONTENT_TYPE, "text/plain")
        .body(Body::empty())
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), 400);
    assert_eq!(
        json_body(response).await,
        json!({"error":"Unsupported MCP protocol version"})
    );

    for authorizations in [
        vec![bearer.clone(), bearer.clone()],
        vec![bearer.replacen("Bearer", "bearer", 1)],
        vec![],
    ] {
        let mut request =
            Request::post("/api/v1/agent-tools").header(header::CONTENT_TYPE, "text/plain");
        for authorization in authorizations {
            request = request.header(header::AUTHORIZATION, authorization);
        }
        let request = request.body(Body::empty()).unwrap();
        let response = router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), 401);
        assert_eq!(response.headers()["www-authenticate"], "Bearer");
        assert_eq!(
            json_body(response).await,
            json!({"error":"Agent access capability is not valid"})
        );
    }

    let request = Request::post("/api/v1/agent-tools")
        .header(header::AUTHORIZATION, &bearer)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::empty())
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), 415);
    assert_eq!(
        json_body(response).await,
        json!({"error":"application/json is required"})
    );

    let request = Request::post("/api/v1/agent-tools")
        .header(header::AUTHORIZATION, &bearer)
        .header(header::CONTENT_TYPE, "application/json; charset=utf-8")
        .body(Body::from(r#"{"jsonrpc":"2.0","id":9,"method":"ping"}"#))
        .unwrap();
    let response = router.oneshot(request).await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        json_body(response).await,
        json!({"jsonrpc":"2.0","id":9,"result":{}})
    );
}

#[tokio::test]
async fn capability_limit_preserves_rate_error() {
    let router = mcp::agent_access_router(
        PROBLEMS,
        Arc::new(Setup::default()),
        Arc::new(Setup::default()),
    );
    let ping = br#"{"jsonrpc":"2.0","id":7,"method":"ping"}"#;
    let suffix = "a".repeat(64);
    let started = std::time::Instant::now();
    for _ in 0..60 {
        let response = request_with_suffix(&router, ping.to_vec(), &suffix).await;
        assert_eq!(response.status(), 200);
    }
    let response = request_with_suffix(&router, ping.to_vec(), &suffix).await;
    assert!(started.elapsed() < std::time::Duration::from_secs(60));
    assert_eq!(response.status(), 429);
    assert_eq!(response.headers()["retry-after"], "60");
    assert_eq!(
        json_body(response).await,
        json!({"error":"Agent access request limit reached"})
    );

    let response = request_with_suffix(&router, ping.to_vec(), &"b".repeat(64)).await;
    assert_eq!(response.status(), 200);
    assert_eq!(
        json_body(response).await,
        json!({"jsonrpc":"2.0","id":7,"result":{}})
    );
}

#[path = "../../cma-api-rest/tests/support/agent_records.rs"]
mod agent_records;

struct UnusedRuntimeResources;

#[async_trait::async_trait]
impl layer2_core::sandbox::SandboxResourceReader for UnusedRuntimeResources {
    async fn sandbox_resources(
        &self,
        _: &layer2_core::sandbox::Sandbox,
    ) -> Result<
        layer2_core::sandbox::SandboxResourceReading,
        layer2_core::sandbox::SandboxResourceReadError,
    > {
        panic!("terminal refusal must not read runtime resources")
    }
}

#[tokio::test]
async fn terminal_router_requires_the_existing_agent_read_authority() {
    use agent_records::{insert_agent, sandbox, seeded_agent, workspace, OWNER};
    use axum::http::StatusCode;
    use cma_api_rest::AuthenticatedSubject;
    use layer2_core::{
        sandbox::{
            store::{InMemorySandboxStore, SandboxStore, WorkspaceStore},
            AgentReadService, AgentStatus,
        },
        Authorization, Capability, SubjectId,
    };

    let store = Arc::new(InMemorySandboxStore::default());
    store
        .create_sandbox(sandbox("sbx_route", OWNER))
        .await
        .unwrap();
    store
        .create_workspace(workspace("wks_route", "sbx_route", OWNER))
        .await
        .unwrap();
    insert_agent(
        &store,
        seeded_agent("agt_terminal", AgentStatus::Ready, 2, None),
        vec![],
    )
    .await;
    let router = cma_api_tools::pty::router(AgentReadService::new(
        store,
        Arc::new(UnusedRuntimeResources),
    ));
    for (subject, status, code) in [
        (
            Some(OWNER),
            StatusCode::NOT_IMPLEMENTED,
            "capability_unsupported",
        ),
        (Some("owner-b"), StatusCode::NOT_FOUND, "agent_not_found"),
        (None, StatusCode::UNAUTHORIZED, "not_authenticated"),
    ] {
        let mut request = Request::get("/api/v1/agents/agt_terminal/terminal")
            .body(Body::empty())
            .unwrap();
        if let Some(subject) = subject {
            request
                .extensions_mut()
                .insert(AuthenticatedSubject(SubjectId::new(subject)));
            request
                .extensions_mut()
                .insert(Authorization::new([Capability::UseOwnSandboxes]));
        }
        let response = router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), status);
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "application/problem+json"
        );
        let body = json_body(response).await;
        assert_eq!(body["code"], code);
        if status == StatusCode::NOT_IMPLEMENTED {
            assert_eq!(body["capability"], "terminal");
        }
    }
}

struct Questions;

#[async_trait::async_trait]
impl layer2_core::guild_shares::work::GuildQuestionTool for Questions {
    async fn ask_question(
        &self,
        _: &layer2_core::guild_shares::work::GuildQuestionCaller,
        _: &str,
        _: &str,
    ) -> Result<(), layer2_core::guild_shares::work::GuildQuestionError> {
        panic!("discovery does not invoke Guild")
    }
}

#[tokio::test]
async fn guild_discovery_and_dispatch_use_the_exact_name() {
    use cma_api_tools::request_rules::is_guild_question_tool;

    assert!(is_guild_question_tool("guild_ask"));
    assert!(!is_guild_question_tool("Guild_ask"));
    assert!(!is_guild_question_tool("guild_ask_extra"));
    let list = br#"{"jsonrpc":"2.0","id":7,"method":"tools/list","params":{}}"#;
    let questions: Arc<dyn layer2_core::guild_shares::work::GuildQuestionTool> =
        Arc::new(Questions);
    for port in [None, Some(questions)] {
        let expected = port.is_some();
        let router = mcp::agent_platform_tools_router(
            PROBLEMS,
            Arc::new(Setup::default()),
            Arc::new(Setup::default()),
            None,
            None,
            "",
            None,
            port,
        );
        let response = request_with_suffix(&router, list.to_vec(), &"a".repeat(64)).await;
        let body = json_body(response).await;
        let tools = body["result"]["tools"].as_array().unwrap();
        assert_eq!(
            tools.iter().any(|tool| tool["name"] == "guild_ask"),
            expected
        );
        if expected {
            assert_eq!(tools.last().unwrap()["name"], "guild_ask");
        }
    }
}

#[test]
fn terminal_openapi_matches_the_previous_rest_fragment() {
    use utoipa::OpenApi as _;

    mod previous {
        use cma_api_rest::rest;

        #[utoipa::path(get, path = "/api/v1/agents/{id}/terminal", tag = "agents",
            params(("id" = String, Path)), responses((status = 501, body = rest::ProblemDocument),
            (status = 404, body = rest::ProblemDocument)))]
        #[allow(dead_code)]
        fn terminal() {}

        #[derive(utoipa::OpenApi)]
        #[openapi(paths(terminal))]
        pub(super) struct TerminalDoc;
    }

    let old = previous::TerminalDoc::openapi();
    let new = cma_api_tools::pty::document();
    assert_eq!(
        serde_json::to_vec(&old.paths).unwrap(),
        serde_json::to_vec(&new.paths).unwrap()
    );
}

#[path = "../src/test_support.rs"]
mod mcp_fixture;

#[tokio::test]
async fn tool_calls_preserve_request_ids_and_admission_checks() {
    use mcp_fixture::{body, request, rpc, Stub};
    use std::sync::atomic::Ordering;

    let stub = Stub::new(true);
    let router = mcp::agent_access_router(PROBLEMS, stub.clone(), stub.clone());
    let call = |name, arguments| rpc("tools/call", json!({"name": name, "arguments": arguments}));
    let send = async |router: Router, input: Value| {
        body(router.oneshot(request(&stub, &input)).await.unwrap()).await
    };

    let proposal = json!({"request_key":"req-1","services":["api-github"],"reason":"review"});
    let mut missing = call("agent_key_scope_revision", proposal.clone());
    missing.as_object_mut().unwrap().remove("id");
    let refused = send(router.clone(), missing).await;
    assert!(refused["id"].is_null());
    assert_eq!(refused["error"]["code"], -32600);

    let invalid = json!({"request_key":"bad key","services":["api-github"],"reason":"review"});
    let refused = send(router.clone(), call("agent_key_scope_revision", invalid)).await;
    assert_eq!(refused["id"], 7);
    assert_eq!(refused["error"]["code"], -32602);
    assert!(stub.proposals.lock().unwrap().is_empty());
    let accepted = send(router.clone(), call("agent_key_scope_revision", proposal)).await;
    assert_eq!(accepted["id"], 7);
    assert!(accepted.get("result").is_some());
    assert_eq!(stub.proposals.lock().unwrap().len(), 1);

    let catalog = call("service_catalog_search", json!({"slug":"notes"}));
    let refused = send(router.clone(), catalog.clone()).await;
    assert_eq!(refused["error"]["message"], "Unknown tool");
    assert_eq!(stub.searches.load(Ordering::SeqCst), 0);
    stub.catalog.store(true, Ordering::SeqCst);
    let found = send(router, catalog).await;
    assert_eq!(found["id"], 7);
    assert_eq!(found["result"]["structuredContent"]["status"], "found");
    assert_eq!(stub.searches.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn guild_tool_dispatch_uses_one_exact_name() {
    use mcp_fixture::{body, request, rpc, Stub};

    let stub = Stub::new(true);
    let router = mcp::agent_access_router(PROBLEMS, stub.clone(), stub.clone());
    let arguments = json!({"turn":"turn-ref","question":"Which input should I use?"});
    let call = |name| rpc("tools/call", json!({"name":name,"arguments":arguments}));
    let guild = body(
        router
            .clone()
            .oneshot(request(&stub, &call("guild_ask")))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(
        guild,
        json!({"jsonrpc":"2.0","id":7,"result":{
            "isError":true,
            "structuredContent":{"status":"guild_turn_required"},
            "content":[{"type":"text","text":"guild_ask requires the current Guild task turn."}]
        }})
    );
    let unknown = body(
        router
            .oneshot(request(&stub, &call("Guild_ask")))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(
        unknown,
        json!({"jsonrpc":"2.0","id":7,"error":{"code":-32602,"message":"Unknown tool"}})
    );
}

#[tokio::test]
async fn proposal_refusals_preserve_http_and_rpc_responses() {
    use mcp_fixture::{body, request, rpc, Stub};
    use AgentAccessError as Error;

    let stub = Stub::new(true);
    let router = mcp::agent_access_router(PROBLEMS, stub.clone(), stub.clone());
    let input = rpc(
        "tools/call",
        json!({"name":"agent_key_scope_revision","arguments":{
            "request_key":"req-review","services":["api-github"],"reason":"review"
        }}),
    );
    let send = async |error| {
        *stub.failure.lock().unwrap() = Some(error);
        router
            .clone()
            .oneshot(request(&stub, &input))
            .await
            .unwrap()
    };

    let deletion = send(Error::AccountDeletionInProgress).await;
    assert_eq!(deletion.status(), 403);
    assert_eq!(
        deletion.headers()[header::CONTENT_TYPE],
        "application/problem+json"
    );
    assert_eq!(
        body(deletion).await,
        json!({
            "type":"https://spec.chrono-ai.fun/cma/1.0/problems/account-deletion-in-progress",
            "title":"account deletion in progress",
            "status":403,
            "detail":"Account deletion is in progress.",
            "code":"account_deletion_in_progress"
        })
    );

    for (error, structured) in [
        (Error::CatalogUnlisted, json!({"status":"unlisted"})),
        (
            Error::CatalogUnavailable,
            json!({"status":"unavailable","retryable":true}),
        ),
        (
            Error::CatalogSlugCollision,
            json!({
                "status":"unavailable",
                "retryable":false,
                "reason":"Remove the conflicting personal service before granting access to the official service."
            }),
        ),
    ] {
        let response = send(error).await;
        assert_eq!(response.status(), 200);
        assert_eq!(
            body(response).await,
            json!({"jsonrpc":"2.0","id":7,"result":{
                "structuredContent":structured,
                "content":[{"type":"text","text":structured.to_string()}]
            }})
        );
    }

    for (error, guidance) in [
        (
            Error::Conflict,
            "This request key or retry predecessor is already bound to another attempt. Reuse the exact original proposal to observe it. After a failed result, use its next_request with a new request_key and retry_of; never change an existing key's services or reason.",
        ),
        (Error::Invalid, "The access request is invalid"),
        (Error::NotFound, "This Agent can no longer request access"),
        (Error::Forbidden, "This Agent can no longer request access"),
        (
            Error::OwnerAuthorityRequired,
            "The owner must authorize the requested service and backing resources",
        ),
        (
            Error::ServiceConnectionRequired,
            "The owner must authorize the requested service and backing resources",
        ),
        (
            Error::StaleGithubApproval,
            "The owner must authorize the requested service and backing resources",
        ),
        (
            Error::CatalogChanged,
            "The service listing changed. Verify the listing before requesting access.",
        ),
        (
            Error::Unavailable,
            "Access request could not be confirmed; retry with the same request_key",
        ),
    ] {
        let response = send(error).await;
        assert_eq!(response.status(), 200);
        assert_eq!(
            body(response).await,
            json!({"jsonrpc":"2.0","id":7,"result":{
                "content":[{"type":"text","text":guidance}],"isError":true
            }})
        );
    }
}

#[tokio::test]
async fn catalog_refuses_invalid_selectors_before_admission() {
    use mcp_fixture::{body, request, rpc, Stub};
    use std::sync::atomic::Ordering;

    let stub = Stub::new(true);
    stub.catalog.store(true, Ordering::SeqCst);
    let router = mcp::agent_access_router(PROBLEMS, stub.clone(), stub.clone());
    let call = |arguments| {
        rpc(
            "tools/call",
            json!({"name":"service_catalog_search","arguments":arguments}),
        )
    };

    for arguments in [
        json!({"query":"notes","limit":21}),
        json!({"query":"notes","limit":0}),
        json!({"query":"\u{a0}notes"}),
        json!({"query":"notes\u{200b}"}),
        json!({"query":"é".repeat(65)}),
        json!({"query":""}),
        json!({"slug":"notes:read"}),
        json!({"catalog_id":"notes/read"}),
        json!({"catalog_id":"catalog-notes","slug":"notes"}),
    ] {
        let refused = body(
            router
                .clone()
                .oneshot(request(&stub, &call(arguments)))
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(
            refused,
            json!({"jsonrpc":"2.0","id":7,"error":{"code":-32602,"message":"Invalid catalog selector"}})
        );
    }
    assert_eq!(stub.searches.load(Ordering::SeqCst), 0);

    for arguments in [
        json!({"query":"notes","limit":20}),
        json!({"slug":"notes"}),
        json!({"catalog_id":"catalog-notes"}),
    ] {
        let found = body(
            router
                .clone()
                .oneshot(request(&stub, &call(arguments)))
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(found["id"], 7);
        assert_eq!(found["result"]["structuredContent"]["status"], "found");
    }
    let unlisted = body(
        router
            .oneshot(request(
                &stub,
                &call(json!({"catalog_id":"missing:entry.2"})),
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(
        unlisted["result"]["structuredContent"]["status"],
        "unlisted"
    );
    assert_eq!(stub.searches.load(Ordering::SeqCst), 4);
}

#[test]
fn catalog_selector_proof_matches_domain_validation() {
    use cma_api_tools::request_rules::{valid_catalog_selector, CatalogSelector};
    use layer2_core::sandbox::agent_access_catalog::CatalogLookup;

    // Check both edges and the interior at the Unicode control and special-format boundaries,
    // plus both sides of the UTF-8 byte limit.
    for scalar in ('\0'..='\u{9f}').chain([
        'é', '中', '\u{a0}', '\u{061b}', '\u{061c}', '\u{061d}', '\u{1680}', '\u{200a}',
        '\u{200b}', '\u{200f}', '\u{2010}', '\u{2027}', '\u{2028}', '\u{202e}', '\u{202f}',
        '\u{205f}', '\u{2060}', '\u{206f}', '\u{2070}', '\u{3000}', '\u{feff}',
    ]) {
        for text in [
            format!("{scalar}a"),
            format!("a{scalar}b"),
            format!("a{scalar}"),
        ] {
            for limit in [None, Some(0), Some(1), Some(20), Some(21)] {
                assert_eq!(
                    valid_catalog_selector(CatalogSelector::Query { text: &text, limit }),
                    (CatalogLookup::Search {
                        query: text.clone(),
                        limit
                    })
                    .validate()
                    .is_ok(),
                    "query {text:?}, limit {limit:?}"
                );
            }
            assert_eq!(
                valid_catalog_selector(CatalogSelector::Id(&text)),
                (CatalogLookup::CatalogId {
                    catalog_id: text.clone()
                })
                .validate()
                .is_ok(),
                "catalog id {text:?}"
            );
            assert_eq!(
                valid_catalog_selector(CatalogSelector::Slug(&text)),
                (CatalogLookup::Slug { slug: text.clone() })
                    .validate()
                    .is_ok(),
                "slug {text:?}"
            );
        }
    }
    for text in [String::new(), "é".repeat(64), "é".repeat(65)] {
        assert_eq!(
            valid_catalog_selector(CatalogSelector::Query {
                text: &text,
                limit: None
            }),
            (CatalogLookup::Search {
                query: text.clone(),
                limit: None
            })
            .validate()
            .is_ok(),
            "query {text:?}"
        );
    }
    for length in [128, 129] {
        let text = "a".repeat(length);
        assert_eq!(
            valid_catalog_selector(CatalogSelector::Slug(&text)),
            (CatalogLookup::Slug { slug: text.clone() })
                .validate()
                .is_ok(),
        );
    }
}

#[tokio::test]
async fn rpc_decode_and_id_preserve_exact_wire_failures() {
    let router = mcp::agent_access_router(
        PROBLEMS,
        Arc::new(Setup::default()),
        Arc::new(Setup::default()),
    );
    for (body, code) in [
        (r#"{"jsonrpc":"2.0""#, -32700),
        (r#"{"jsonrpc":"2.0","method":"ping","extra":true}"#, -32600),
        (r#"{"jsonrpc":"2.0","method":"ping","id":null}"#, -32600),
        (r#"{"jsonrpc":"2.0","method":"ping","id":"\u0085"}"#, -32600),
        (r#"{"jsonrpc":"2.0","method":"ping","id":1.25}"#, -32600),
    ] {
        let response =
            request_with_suffix(&router, body.as_bytes().to_vec(), &"a".repeat(64)).await;
        assert_eq!(response.status(), 200);
        assert_eq!(
            json_body(response).await,
            json!({"jsonrpc":"2.0","id":null,"error":{"code":code,"message":"Invalid JSON-RPC request"}})
        );
    }
    let response = request_with_suffix(
        &router,
        br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#.to_vec(),
        &"a".repeat(64),
    )
    .await;
    assert_eq!(response.status(), 202);
}

struct HeldToolAuthentication;

#[async_trait::async_trait]
impl AgentAccessToolAuthenticator for HeldToolAuthentication {
    async fn authenticate_setup(&self, _: &str) -> Result<(), AgentAccessError> {
        panic!("the request is a tool call")
    }

    async fn authenticate(&self, _: &str) -> Result<AgentAccessRequester, AgentAccessError> {
        std::future::pending().await
    }
}

#[tokio::test(start_paused = true)]
async fn recovery_deadline_applies_only_to_the_exact_tool_call() {
    let router = mcp::agent_access_router(
        PROBLEMS,
        Arc::new(HeldToolAuthentication),
        Arc::new(Setup::default()),
    );
    for (name, seconds) in [
        ("describe_computer_recovery", 10),
        ("describe_computer_recovery_extra", 15),
    ] {
        let request = json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":name,"arguments":{}}});
        let start = tokio::time::Instant::now();
        let response = request_with_suffix(
            &router,
            serde_json::to_vec(&request).unwrap(),
            &"a".repeat(64),
        )
        .await;
        assert_eq!(response.status(), 503);
        assert_eq!(start.elapsed().as_secs(), seconds);
    }
}

#[tokio::test(start_paused = true)]
async fn processing_queue_refuses_at_the_original_deadline() {
    let router = mcp::agent_access_router(
        PROBLEMS,
        Arc::new(HeldToolAuthentication),
        Arc::new(Setup::default()),
    );
    let request = || {
        br#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"agent_key_scope_revision","arguments":{}}}"#.to_vec()
    };
    let held = (0..32)
        .map(|_| {
            let router = router.clone();
            let body = request();
            tokio::spawn(async move { request_with_suffix(&router, body, &"a".repeat(64)).await })
        })
        .collect::<Vec<_>>();
    tokio::task::yield_now().await;

    let start = tokio::time::Instant::now();
    let response = request_with_suffix(&router, request(), &"a".repeat(64)).await;
    assert_eq!(response.status(), 429);
    assert_eq!(start.elapsed().as_secs(), 2);
    for job in held {
        job.abort();
    }
}

struct UnavailableCatalog(AgentAccessError);

#[async_trait::async_trait]
impl AgentAccessToolAdmission for UnavailableCatalog {
    fn supports_catalog_lookup(&self) -> bool {
        true
    }

    async fn search_catalog(
        &self,
        identity: AgentAccessRequester,
        lookup: layer2_core::sandbox::agent_access_catalog::CatalogLookup,
    ) -> Result<layer2_core::sandbox::agent_access_catalog::CatalogSearch, AgentAccessError> {
        assert_eq!(identity, mcp_fixture::requester());
        assert!(matches!(
            lookup,
            layer2_core::sandbox::agent_access_catalog::CatalogLookup::Slug { slug } if slug == "notes"
        ));
        Err(self.0.clone())
    }

    async fn request(
        &self,
        _: AgentAccessRequester,
        _: AgentAccessProposal,
    ) -> Result<AgentAccessRequest, AgentAccessError> {
        panic!("the catalog request never proposes a change")
    }
}

#[tokio::test]
async fn catalog_preserves_retry_and_authentication_refusals() {
    use mcp_fixture::{request, rpc, Stub};

    let caller = Stub::new(true);
    let input = rpc(
        "tools/call",
        json!({"name":"service_catalog_search","arguments":{"slug":"notes"}}),
    );
    for (error, status) in [
        (AgentAccessError::Unavailable, 200),
        (AgentAccessError::Forbidden, 401),
    ] {
        let router = mcp::agent_access_router(
            PROBLEMS,
            caller.clone(),
            Arc::new(UnavailableCatalog(error)),
        );
        let response = router.oneshot(request(&caller, &input)).await.unwrap();
        assert_eq!(response.status(), status);
        if status == 200 {
            let result = json_body(response).await;
            assert_eq!(result["id"], 7);
            assert_eq!(
                result["result"]["structuredContent"],
                json!({"status":"unavailable","retryable":true})
            );
        } else {
            assert_eq!(response.headers()["www-authenticate"], "Bearer");
        }
    }
}

#[tokio::test]
async fn header_parser_keeps_normalized_mime_and_exact_protocol() {
    let router = mcp::agent_access_router(
        PROBLEMS,
        Arc::new(Setup::default()),
        Arc::new(Setup::default()),
    );
    let bearer = format!("Bearer cma_at_{}", "a".repeat(64));
    for (version, media, status) in [
        ("2025-06-18", "Application/JSON; charset=utf-8", 200),
        ("2025-06-18", "application/json+custom", 200),
        ("2025-06-18", "application/problem+json", 415),
        ("2025-06-18", "text/json", 415),
        ("2025-06-18", "application/json; invalid", 415),
        ("2025-06-18 ", "application/json", 400),
        ("2024-11-05", "application/json", 400),
    ] {
        let request = Request::post("/api/v1/agent-tools")
            .header("mcp-protocol-version", version)
            .header(header::AUTHORIZATION, &bearer)
            .header(header::CONTENT_TYPE, media)
            .body(Body::from(r#"{"jsonrpc":"2.0","id":7,"method":"ping"}"#))
            .unwrap();
        let response = router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), status, "{version:?} {media:?}");
        assert_eq!(response.headers()["mcp-protocol-version"], "2025-06-18");
        assert_eq!(response.headers()["cache-control"], "no-store");
        assert_eq!(response.headers()["x-content-type-options"], "nosniff");
    }
}

#[tokio::test]
async fn disabled_tool_ports_refuse_before_inspecting_arguments() {
    use mcp_fixture::{body, request, rpc, Stub};

    let stub = Stub::new(true);
    let router = mcp::agent_access_router(PROBLEMS, stub.clone(), stub.clone());
    for name in [
        "publish_document",
        "update_document",
        "describe_deliverable",
        "describe_computer_recovery",
    ] {
        let call = rpc(
            "tools/call",
            json!({"name": name, "arguments": {"extra": true}}),
        );
        let response = router.clone().oneshot(request(&stub, &call)).await.unwrap();
        assert_eq!(
            body(response).await,
            json!({"jsonrpc":"2.0","id":7,"error":{"code":-32602,"message":"Unknown tool"}})
        );
    }
    assert!(stub.proposals.lock().unwrap().is_empty());
}

#[tokio::test]
async fn document_tools_preserve_publication_and_revision_authority() {
    use layer2_core::document_artifacts::{
        memory::{MemoryDocumentBlobs, MemoryDocuments},
        DocumentService,
    };
    use mcp_fixture::{body, request, rpc, Stub};

    let stub = Stub::new(true);
    let documents = DocumentService::new(
        Arc::new(MemoryDocuments::default()),
        Arc::new(MemoryDocumentBlobs::default()),
    );
    let router = mcp::agent_tools_router(
        PROBLEMS,
        stub.clone(),
        stub.clone(),
        Some(documents),
        "https://cma.example",
    );
    let initialize = rpc(
        "initialize",
        json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"fixture"}}),
    );
    let response = router
        .clone()
        .oneshot(request(&stub, &initialize))
        .await
        .unwrap();
    let content = body(response).await;
    assert!(content["result"]["instructions"]
        .as_str()
        .unwrap()
        .contains("publish_document"));
    let list = rpc("tools/list", json!({}));
    let response = router.clone().oneshot(request(&stub, &list)).await.unwrap();
    let content = body(response).await;
    let names = content["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        [
            "agent_key_scope_revision",
            "publish_document",
            "update_document"
        ]
    );
    for (name, args) in [
        (
            "publish_document",
            json!({"document_id":"doc_override","expected_revision":1}),
        ),
        (
            "update_document",
            json!({"title":"New","markdown":"Text","request_key":"new"}),
        ),
    ] {
        let call = rpc("tools/call", json!({"name":name,"arguments":args}));
        let response = router.clone().oneshot(request(&stub, &call)).await.unwrap();
        assert_eq!(
            body(response).await["error"]["message"],
            "Invalid document arguments"
        );
    }
    let disabled = mcp::agent_access_router(PROBLEMS, stub.clone(), stub.clone());
    let response = disabled.oneshot(request(&stub, &initialize)).await.unwrap();
    let content = body(response).await;
    assert!(!content["result"]["instructions"]
        .as_str()
        .unwrap()
        .contains("publish_document"));
    let refusal = cma_api_tools::request_rules::document_failure(
        cma_api_tools::request_rules::DocumentFailure::Unavailable,
    );
    assert_eq!(refusal, "Save could not be confirmed. Retry the exact same request_key and content; do not claim the document was published.");
}

#[tokio::test]
async fn only_failed_proposals_offer_the_original_request_as_predecessor() {
    use layer2_core::sandbox::agent_access::AgentAccessStatus;
    use mcp_fixture::{body, request, rpc, Stub};

    let stub = Stub::new(true);
    let router = mcp::agent_access_router(PROBLEMS, stub.clone(), stub.clone());
    let call = rpc(
        "tools/call",
        json!({"name":"agent_key_scope_revision","arguments":{"request_key":"req-1","services":["api-github"],"reason":"review"}}),
    );
    let original = format!("aar_{}", "a".repeat(64));
    for (status, is_error, successor) in [
        (AgentAccessStatus::Pending, false, false),
        (AgentAccessStatus::Connecting, false, false),
        (AgentAccessStatus::Applying, false, false),
        (AgentAccessStatus::Succeeded, false, false),
        (AgentAccessStatus::Denied, true, false),
        (AgentAccessStatus::Failed, true, true),
    ] {
        *stub.returned.lock().unwrap() = Some(AgentAccessRequest {
            id: original.clone(),
            agent_id: mcp_fixture::requester().agent_id,
            status,
            conversation_sequence: Some(3),
            services: vec!["api-github".into()],
            reason: "review".into(),
            retry_of: None,
            error: None,
            github_approval: None,
        });
        let response = router.clone().oneshot(request(&stub, &call)).await.unwrap();
        let response = body(response).await;
        let result = &response["result"];
        let data = &result["structuredContent"];
        assert_eq!(result["isError"], is_error);
        assert_eq!(data["request_id"], original);
        assert_eq!(data.get("next_request").is_some(), successor);
        assert_eq!(data.get("next_request_retry_of").is_some(), successor);
        assert_eq!(data.get("requires_owner_approval").is_some(), successor);
        if successor {
            assert_eq!(data["next_request_retry_of"], original);
            assert_eq!(
                data["next_request"]["request_key"],
                format!("retry:{original}")
            );
            assert_eq!(data["requires_owner_approval"], true);
        }
    }
}

#[test]
fn delivery_refusals_keep_authority_private_and_distinguish_retry() {
    use cma_api_tools::request_rules::{deliverable_failure, DeliverableFailure};
    for (error, code, retry) in [
        (DeliverableFailure::Inaccessible, "not_accessible", false),
        (
            DeliverableFailure::DependencyUnavailable,
            "verification_unavailable",
            true,
        ),
        (
            DeliverableFailure::CapabilityUnavailable,
            "verification_unavailable",
            false,
        ),
        (DeliverableFailure::Busy, "runtime_busy", true),
    ] {
        let (actual, retryable, instruction) = deliverable_failure(error);
        assert_eq!((actual, retryable), (code, retry));
        assert!(!instruction.is_empty());
    }
}

#[test]
fn recovery_guidance_omits_only_recheck() {
    use cma_api_tools::request_rules::{show_recovery_action, RecoveryActionKind};
    for action in [
        RecoveryActionKind::OpenScreen,
        RecoveryActionKind::EnableBrowser,
        RecoveryActionKind::TakeControl,
        RecoveryActionKind::ManualReview,
    ] {
        assert!(show_recovery_action(action));
    }
    assert!(!show_recovery_action(RecoveryActionKind::Recheck));
}

struct GuildOutcome;

#[async_trait::async_trait]
impl layer2_core::guild_shares::work::GuildQuestionTool for GuildOutcome {
    async fn ask_question(
        &self,
        caller: &layer2_core::guild_shares::work::GuildQuestionCaller,
        turn: &str,
        question: &str,
    ) -> Result<(), layer2_core::guild_shares::work::GuildQuestionError> {
        use layer2_core::guild_shares::work::GuildQuestionError;
        let original = mcp_fixture::requester();
        assert_eq!(caller.agent_id, original.agent_id);
        assert_eq!(caller.owner, original.owner);
        assert_eq!(caller.sandbox_id, original.sandbox_id);
        assert_eq!(caller.conversation, original.conversation);
        assert_eq!(question, "private question");
        match turn {
            "held" => Ok(()),
            "lost" => Err(GuildQuestionError::Lost),
            "ended" => Err(GuildQuestionError::GrantEnded),
            "pending" => Err(GuildQuestionError::Pending),
            _ => Err(GuildQuestionError::Unavailable),
        }
    }
}

#[tokio::test]
async fn guild_outcomes_preserve_current_authority_and_fixed_guidance() {
    use mcp_fixture::{body, request, rpc, Stub};
    let stub = Stub::new(true);
    let router = mcp::agent_platform_tools_router(
        PROBLEMS,
        stub.clone(),
        stub.clone(),
        None,
        None,
        "",
        None,
        Some(Arc::new(GuildOutcome)),
    );
    for (turn, status, error) in [
        ("held", "posted", false),
        ("lost", "guild_run_lost", true),
        ("ended", "guild_grant_ended", true),
        ("pending", "guild_question_pending", true),
        ("other", "guild_question_unavailable", true),
    ] {
        let call = rpc(
            "tools/call",
            json!({"name":"guild_ask","arguments":{"turn":turn,"question":"private question"}}),
        );
        let response = router.clone().oneshot(request(&stub, &call)).await.unwrap();
        let response = body(response).await;
        assert_eq!(response["id"], 7);
        assert_eq!(response["result"]["isError"], error);
        assert_eq!(response["result"]["structuredContent"]["status"], status);
        assert!(!response.to_string().contains("private question"));
    }
}

#[test]
fn capability_window_keeps_the_original_start_until_expiry() {
    use cma_api_tools::request_rules::{rate_entry, rate_window_live};

    let started = 10;
    assert_eq!(
        rate_entry(1024, Some((started, 59)), 59),
        Some((started, 60))
    );
    assert_eq!(rate_entry(1024, Some((started, 60)), 59), None);
    assert_eq!(rate_entry(1024, None, 60), None);
    assert_eq!(rate_entry(1023, None, 60), Some((60, 1)));
    assert!(rate_window_live(59_999_999_999));
    assert!(!rate_window_live(60_000_000_000));
}

#[test]
fn diagnostics_keep_the_two_availability_labels() {
    use cma_api_tools::request_rules::{availability_reason, UnavailableReason};

    assert_eq!(availability_reason(None), None);
    assert_eq!(
        availability_reason(Some(UnavailableReason::AcceptTimeout)),
        Some("accept_timeout")
    );
    assert_eq!(
        availability_reason(Some(UnavailableReason::AuthenticationUnavailable)),
        Some("authentication_unavailable")
    );
}

#[test]
fn discovery_and_refusal_plans_pin_the_wire_values() {
    use cma_api_tools::request_rules::{agent_card_plan, interface_refusal, UnavailableInterface};

    let card = agent_card_plan("https://cma.example", "1.2.3");
    assert_eq!((card.name, card.url, card.version, card.cache_control),
        ("CMA Codex provider", "https://cma.example", "1.2.3", "no-store"));
    assert_eq!(
        [card.streaming, card.activity_items, card.client_tools, card.cancel, card.rich_input],
        [true, true, false, true, false]
    );
    assert_eq!(
        [card.binding, card.conversation, card.responses, card.scheme],
        ["/api/v1/cmaeg/bindings/{binding_id}", "/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}",
            "/api/v2/responses", "bearer-agent-key"]
    );
    for (protocol, name, detail) in [
        (UnavailableInterface::A2a, "a2a", "The a2a interface is not yet available."),
        (UnavailableInterface::Mcp, "mcp", "The mcp interface is not yet available."),
    ] {
        let refusal = interface_refusal(protocol);
        assert_eq!(refusal.status, 501);
        assert_eq!(refusal.problem, "interface-not-available");
        assert_eq!(refusal.code, "interface_not_available");
        assert_eq!(refusal.cache_control, "no-store");
        assert_eq!(refusal.interface, name);
        assert_eq!(refusal.detail, detail);
    }
}

#[test]
fn public_base_end_discards_only_trailing_slashes() {
    use cma_api_tools::request_rules::public_base_end;

    for (base, expected) in [
        ("", ""),
        ("///", ""),
        ("a/b", "a/b"),
        ("https://cma.example/é///", "https://cma.example/é"),
    ] {
        assert_eq!(&base[..public_base_end(base.as_bytes())], expected);
    }
}
