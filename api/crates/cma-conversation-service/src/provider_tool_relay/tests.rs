use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use tower::ServiceExt;

const SECRET: &str = "issuer-secret";
fn capability() -> String {
    format!("cma_pt_{}_{}", "a".repeat(64), "b".repeat(64))
}
struct Source {
    upstream: url::Url,
    confirmed: bool,
}
#[async_trait::async_trait]
impl AuthoritySource for Source {
    type Credential = &'static str;

    async fn current(
        &self,
        value: &str,
        setup: bool,
    ) -> Result<(url::Url, Self::Credential), Response> {
        if value != capability() || !setup && !self.confirmed {
            return Err(StatusCode::UNAUTHORIZED.into_response());
        }
        Ok((self.upstream.clone(), SECRET))
    }
}

async fn remote(mode: u8) -> (url::Url, Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let observed = calls.clone();
    let trap = calls.clone();
    let app = Router::new()
        .route(
            "/mcp",
            post(move |request: Request| {
                let calls = observed.clone();
                async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    assert_eq!(
                        request.headers().get(header::AUTHORIZATION).unwrap(),
                        "Bearer issuer-secret"
                    );
                    for header in [
                        "origin",
                        "cookie",
                        "proxy-authorization",
                        "x-forwarded-host",
                        "x-destination",
                    ] {
                        assert!(!request.headers().contains_key(header));
                    }
                    match mode {
                        1 => (
                            StatusCode::TEMPORARY_REDIRECT,
                            [(header::LOCATION, "/trap")],
                            "redirect",
                        )
                            .into_response(),
                        2 => (
                            [(header::CONTENT_TYPE, "application/json")],
                            r#"{"result":"\u0069ssuer-secret"}"#,
                        )
                            .into_response(),
                        3 => Response::new(Body::from(vec![b'x'; RESPONSE_BYTES + 1])),
                        4 => ([(header::CONTENT_ENCODING, "gzip")], "{}").into_response(),
                        5 => r#"{"result":[{"\u0069ssuer-secret":null}]}"#.into_response(),
                        6 => "unfinished-json".into_response(),
                        7 => StatusCode::NO_CONTENT.into_response(),
                        8 => (
                            [("x-relay-first", "safe"), ("x-relay-last", SECRET)],
                            "{}",
                        )
                            .into_response(),
                        _ => (
                            [(header::CONTENT_TYPE, "application/json")],
                            r#"{"jsonrpc":"2.0","id":1,"result":{"ok":true}}"#,
                        )
                            .into_response(),
                    }
                }
            }),
        )
        .route(
            "/trap",
            post(move || {
                let trap = trap.clone();
                async move {
                    trap.fetch_add(1, Ordering::SeqCst);
                    StatusCode::OK
                }
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint =
        url::Url::parse(&format!("http://{}/mcp", listener.local_addr().unwrap())).unwrap();
    let task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (endpoint, calls, task)
}

fn request(body: impl Into<Body>) -> Request {
    Request::builder()
        .method("POST")
        .uri("/api/v1/provider-tools")
        .header(header::AUTHORIZATION, format!("Bearer {}", capability()))
        .header(header::CONTENT_TYPE, "application/json")
        .header("origin", "https://evil.example")
        .header("cookie", "ambient-cookie")
        .header("proxy-authorization", "another-secret")
        .header("x-destination", "https://evil.example")
        .header("x-forwarded-host", "evil.example")
        .body(body.into())
        .unwrap()
}

#[tokio::test]
async fn relay_uses_only_fixed_custody_and_pending_setup_has_no_tool_effect() {
    let (upstream, calls, task) = remote(0).await;
    let app = router(Source {
        upstream,
        confirmed: false,
    });
    let response = app
        .clone()
        .oneshot(request(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert!(to_bytes(response.into_body(), 1024)
        .await
        .unwrap()
        .windows(4)
        .any(|v| v == b"true"));
    let response = app
        .oneshot(request(
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"send"}}"#,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    task.abort();
}

#[tokio::test]
async fn relay_refuses_redirect_encoded_or_oversized_responses_and_escaped_credentials() {
    for mode in [1, 2, 3, 4, 5, 6, 8] {
        let (upstream, calls, task) = remote(mode).await;
        let app = router(Source {
            upstream,
            confirmed: true,
        });
        let response = app
            .oneshot(request(
                r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"one-effect"}}"#,
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_GATEWAY, "mode {mode}");
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        assert!(!body
            .windows(SECRET.len())
            .any(|part| part == SECRET.as_bytes()));
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "uncertain calls must not retry"
        );
        task.abort();
    }
}

#[tokio::test]
async fn relay_rejects_bad_protocol_batches_destination_overrides_and_large_requests() {
    let (upstream, calls, task) = remote(0).await;
    let app = router(Source {
        upstream,
        confirmed: true,
    });
    for body in [
        r#"[{"jsonrpc":"2.0","method":"tools/list"}]"#,
        r#"{"jsonrpc":"2.0","method":"initialize","method":"tools/call"}"#,
        r#"{"jsonrpc":"2.0","method":"arbitrary"}"#,
        r#"{"jsonrpc":"2.0","method":"tools/list","unexpected":true}"#,
    ] {
        assert_eq!(
            app.clone().oneshot(request(body)).await.unwrap().status(),
            StatusCode::BAD_REQUEST
        );
    }
    let mut override_request = request("{}");
    *override_request.uri_mut() = "/api/v1/provider-tools?destination=https://evil.example"
        .parse()
        .unwrap();
    assert_eq!(
        app.clone()
            .oneshot(override_request)
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    let response = app
        .oneshot(request(vec![b'x'; REQUEST_BYTES + 1]))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    task.abort();
}

#[tokio::test]
async fn relay_refuses_repeated_headers_before_transport() {
    let (upstream, calls, task) = remote(0).await;
    let app = router(Source {
        upstream,
        confirmed: true,
    });
    let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;

    for (header, status) in [
        (header::AUTHORIZATION, StatusCode::UNAUTHORIZED),
        (header::CONTENT_TYPE, StatusCode::UNSUPPORTED_MEDIA_TYPE),
        (header::ACCEPT, StatusCode::BAD_REQUEST),
    ] {
        let mut request = request(body);
        let first = request
            .headers()
            .get(&header)
            .cloned()
            .unwrap_or_else(|| HeaderValue::from_static("application/json"));
        request.headers_mut().insert(header.clone(), first.clone());
        request.headers_mut().append(header, first);
        assert_eq!(app.clone().oneshot(request).await.unwrap().status(), status);
    }

    assert_eq!(calls.load(Ordering::SeqCst), 0);
    task.abort();
}

#[tokio::test(start_paused = true)]
async fn relay_returns_request_timeout_for_an_unfinished_body() {
    let (upstream, calls, task) = remote(0).await;
    let app = router(Source {
        upstream,
        confirmed: true,
    });
    let body = Body::from_stream(futures_util::stream::pending::<
        Result<axum::body::Bytes, std::io::Error>,
    >());
    let response = app.oneshot(request(body)).await.unwrap();
    assert_eq!(response.status(), StatusCode::REQUEST_TIMEOUT);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    task.abort();
}

#[test]
fn decoded_reflection_keeps_empty_credential_behavior() {
    for (json, expected) in [
        ("null", false),
        ("123", false),
        ("false", false),
        ("[]", false),
        ("{}", false),
        (r#"[""]"#, true),
        (r#"{"":null}"#, true),
    ] {
        let value = serde_json::from_str(json).unwrap();
        assert_eq!(reflects(&value, b""), expected, "{json}");
    }
}

#[test]
fn decoded_reflection_checks_later_array_values_and_nested_keys() {
    for (json, expected) in [
        (r#"["first", "issuer-secret"]"#, true),
        (r#"["issuer-secret", "last"]"#, true),
        (r#"{"first":[null,{"issuer-secret":false}]}"#, true),
        (r#"{"first":[null,{"clean":"different"}]}"#, false),
    ] {
        let value = serde_json::from_str(json).unwrap();
        assert_eq!(reflects(&value, SECRET.as_bytes()), expected, "{json}");
    }
}

#[tokio::test]
async fn relay_preserves_an_empty_upstream_body() {
    let (upstream, calls, task) = remote(7).await;
    let response = router(Source {
        upstream,
        confirmed: true,
    })
    .oneshot(request(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#))
    .await
    .unwrap();

    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert!(to_bytes(response.into_body(), 1024)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    task.abort();
}

#[tokio::test(start_paused = true)]
async fn relay_returns_unconfirmed_when_current_authority_stalls() {
    struct Pending;
    #[async_trait::async_trait]
    impl AuthoritySource for Pending {
        type Credential = &'static str;

        async fn current(
            &self,
            _: &str,
            _: bool,
        ) -> Result<(url::Url, Self::Credential), Response> {
            std::future::pending().await
        }
    }

    let started = tokio::time::Instant::now();
    let response = router(Pending)
        .oneshot(request(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    assert_eq!(started.elapsed(), Duration::from_secs(70));
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        to_bytes(response.into_body(), 1024).await.unwrap(),
        "tool response is unconfirmed"
    );
}
