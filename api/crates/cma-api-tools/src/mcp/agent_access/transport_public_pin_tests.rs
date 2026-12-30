use super::*;

fn client_request(stub: &Stub, value: Value) -> HttpRequest<Body> {
    let mut req = request(stub, &value);
    // A client keeps sending this version even if the server constant changes.
    req.headers_mut().insert(
        "mcp-protocol-version",
        HeaderValue::from_static("2025-06-18"),
    );
    req
}

fn assert_header(response: &Response, name: &str, expected: &str) {
    let values = response.headers().get_all(name).iter().collect::<Vec<_>>();
    assert_eq!(values, [expected], "{name}");
}

async fn assert_reply(response: Response, status: u16, expected: &str) {
    assert_eq!(response.status().as_u16(), status);
    assert_header(&response, "cache-control", "no-store");
    assert_header(&response, "x-content-type-options", "nosniff");
    assert_header(&response, "mcp-protocol-version", "2025-06-18");
    if status == 202 {
        assert!(!response.headers().contains_key("content-type"));
    } else {
        assert_header(&response, "content-type", "application/json");
    }
    let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
    assert_eq!(std::str::from_utf8(&bytes).unwrap(), expected);
}

#[tokio::test]
async fn setup_preserves_the_version_server_identity_and_notification_contract() {
    let stub = Stub::new(false);
    let app = stub.router();
    let initialize = json!({
        "jsonrpc": "2.0", "id": "setup", "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "fixture", "version": "1"}
        }
    });
    let response = app
        .clone()
        .oneshot(client_request(&stub, initialize))
        .await
        .unwrap();
    assert_reply(response, 200, concat!(
        r#"{"jsonrpc":"2.0","id":"setup","result":{"protocolVersion":"2025-06-18","#,
        r#""serverInfo":{"name":"cma-agent-access","version":"1"},"capabilities":{"tools":{"listChanged":false}},"#,
        r#""instructions":"Use agent_key_scope_revision when a required NyxID service lacks permission. "#,
        "Reuse request_key only to recover or observe the same attempt. ",
        "When status is failed and the owner asks to retry, submit the returned next_request as a new attempt; ",
        "keep that new key on transport retries. Failed attempts retain their history and do not grant consent to a new attempt. ",
        r#"Wait for owner approval and CMA confirmation before retrying the service. "}}"#,
    )).await;

    for method in ["notifications/initialized", "ping"] {
        let notification = json!({"jsonrpc":"2.0", "method":method});
        let response = app
            .clone()
            .oneshot(client_request(&stub, notification))
            .await
            .unwrap();
        assert_reply(response, 202, "").await;
    }

    let ping = client_request(&stub, rpc("ping", json!({})));
    assert_reply(
        app.oneshot(ping).await.unwrap(),
        200,
        r#"{"jsonrpc":"2.0","id":7,"result":{}}"#,
    )
    .await;
}

#[tokio::test(start_paused = true)]
async fn transport_refusals_keep_their_status_challenge_and_error_body() {
    let stub = Stub::new(true);
    let app = stub.router();
    let ping = || client_request(&stub, rpc("ping", json!({})));

    let mut unauthorized = ping();
    unauthorized.headers_mut().remove(header::AUTHORIZATION);
    let response = app.clone().oneshot(unauthorized).await.unwrap();
    assert_header(&response, "www-authenticate", "Bearer");
    assert_reply(
        response,
        401,
        r#"{"error":"Agent access capability is not valid"}"#,
    )
    .await;

    for (name, value, status, expected) in [
        (
            "origin",
            "null",
            403,
            r#"{"error":"Browser origins are not accepted"}"#,
        ),
        (
            "mcp-protocol-version",
            "1900-01-01",
            400,
            r#"{"error":"Unsupported MCP protocol version"}"#,
        ),
        (
            "content-type",
            "text/plain",
            415,
            r#"{"error":"application/json is required"}"#,
        ),
    ] {
        let mut req = ping();
        req.headers_mut()
            .insert(name, HeaderValue::from_static(value));
        assert_reply(app.clone().oneshot(req).await.unwrap(), status, expected).await;
    }

    let mut oversized = ping();
    *oversized.body_mut() = Body::from(format!(
        r#"{{"jsonrpc":"2.0","method":"ping","params":{{"data":"{}"}}}}"#,
        "x".repeat(16 * 1024)
    ));
    assert_reply(
        app.clone().oneshot(oversized).await.unwrap(),
        413,
        r#"{"error":"MCP request body is too large"}"#,
    )
    .await;

    let mut stalled = ping();
    *stalled.body_mut() = Body::from_stream(futures_util::stream::pending::<
        Result<String, std::io::Error>,
    >());
    assert_reply(
        app.oneshot(stalled).await.unwrap(),
        408,
        r#"{"error":"MCP request body timed out"}"#,
    )
    .await;
}

#[tokio::test]
async fn rate_limit_names_the_retry_delay_and_preserves_the_http_error_shape() {
    let stub = Stub::new(true);
    let ping = || client_request(&stub, rpc("ping", json!({})));
    // The limiter uses std::time. Discard a stalled batch only if its window
    // could have expired, then try once more with a fresh limiter.
    for _ in 0..2 {
        let app = stub.router();
        let start = std::time::Instant::now();
        for _ in 0..60 {
            assert_eq!(app.clone().oneshot(ping()).await.unwrap().status(), 200);
        }
        let response = app.oneshot(ping()).await.unwrap();
        if start.elapsed() >= Duration::from_secs(60) {
            continue;
        }
        assert_header(&response, "retry-after", "60");
        assert_reply(
            response,
            429,
            r#"{"error":"Agent access request limit reached"}"#,
        )
        .await;
        return;
    }
    panic!("neither batch of 61 pings finished inside the 60-second rate window");
}

#[tokio::test]
async fn rpc_refusals_preserve_null_and_echoed_ids_inside_http_success() {
    let stub = Stub::new(true);
    let app = stub.router();
    let mut malformed = client_request(&stub, Value::Null);
    *malformed.body_mut() = Body::from("{");
    assert_reply(
        app.clone().oneshot(malformed).await.unwrap(),
        200,
        r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Invalid JSON-RPC request"}}"#,
    ).await;
    for (input, id, code, message) in [
        (json!([]), "null", -32600, "Invalid JSON-RPC request"),
        (
            json!({"jsonrpc":"2.0","method":"tools/call"}),
            "null",
            -32600,
            "Tool calls require a request ID",
        ),
        (
            rpc("notifications/initialized", json!({})),
            "7",
            -32600,
            "Invalid notification",
        ),
        (rpc("unknown", json!({})), "7", -32601, "Method not found"),
        (
            rpc("initialize", json!({})),
            "7",
            -32602,
            "Invalid initialize parameters",
        ),
        (
            rpc("tools/list", json!({"cursor":"next"})),
            "7",
            -32602,
            "This tool list has no continuation cursor",
        ),
        (
            rpc("tools/call", json!({"name":"unknown","arguments":{}})),
            "7",
            -32602,
            "Unknown tool",
        ),
        (call(json!({})), "7", -32602, "Invalid tool arguments"),
    ] {
        let response = app
            .clone()
            .oneshot(client_request(&stub, input))
            .await
            .unwrap();
        let expected = format!(
            r#"{{"jsonrpc":"2.0","id":{id},"error":{{"code":{code},"message":"{message}"}}}}"#
        );
        assert_reply(response, 200, &expected).await;
    }
}

// Axum applies the layer to each resolved method and its path's fallback.
// Measure the reference router the same way so fallback accounting stays local to Axum.
fn route_services(router: Router) -> usize {
    let count = Arc::new(AtomicUsize::new(0));
    let observed = count.clone();
    let _router = router
        .with_state::<()>(())
        .route_layer(tower::layer::layer_fn(move |service| {
            observed.fetch_add(1, Ordering::Relaxed);
            service
        }));
    count.load(Ordering::Relaxed)
}

#[tokio::test]
async fn both_mcp_routers_expose_only_the_two_pinned_post_bindings() {
    let actual = crate::mcp::router(PROBLEMS).merge(Stub::new(true).router());
    let expected = Router::new()
        .route("/api/v1/mcp", post(|| async {}))
        .route("/api/v1/agent-tools", post(|| async {}));
    let count = route_services(expected);
    assert!(count >= 2);
    assert_eq!(route_services(actual.clone()), count);

    let sibling = HttpRequest::post("/api/v1/other")
        .body(Body::empty())
        .unwrap();
    assert_eq!(actual.clone().oneshot(sibling).await.unwrap().status(), 404);

    for (path, status) in [("/api/v1/mcp", 501), ("/api/v1/agent-tools", 401)] {
        let post = HttpRequest::post(path).body(Body::empty()).unwrap();
        assert_eq!(
            actual.clone().oneshot(post).await.unwrap().status(),
            status,
            "{path}"
        );
        let get = HttpRequest::get(path).body(Body::empty()).unwrap();
        let response = actual.clone().oneshot(get).await.unwrap();
        assert_eq!(response.status(), 405, "{path}");
        assert_header(&response, "allow", "POST");
    }
}
