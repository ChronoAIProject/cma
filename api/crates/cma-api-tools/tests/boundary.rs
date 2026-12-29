use std::sync::Arc;

use axum::{
    body::{to_bytes, Body},
    http::{header, Request},
    response::Response,
    Router,
};
use cma_api_tools::{a2a, mcp, ProblemRenderer};
#[path = "support/problem_renderer.rs"]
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
    let router = a2a::router("https://cma.example/", PROBLEMS);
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

    let refusal = router
        .oneshot(Request::post("/api/v1/a2a").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(refusal.status(), 501);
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
