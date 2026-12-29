use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
    middleware::from_fn_with_state,
    response::Response,
    routing::any,
    Router,
};
use serde_json::{json, Value};
use tower::ServiceExt as _;

use crate::auth::{
    attach_subject, nyxid_proxy, persistence::MemoryAuthStore, AuthMode, AuthState,
    ProviderMetadata,
};

const AGENTS: &str = "/api/v1/agents";
const SANDBOXES: &str = "/api/v1/sandboxes";

fn unavailable_auth() -> Arc<AuthState> {
    let store = Arc::new(MemoryAuthStore::default());
    store.set_unavailable(true);
    AuthState::with_store(
        crate::http_projection_fixture::PROJECTION,
        AuthMode::Provider {
            base_url: "https://identity.example.test".into(),
            public_url: "https://cma.example.test".into(),
            client_id: "fixture-client".into(),
            client_secret: "fixture-value".into(),
        },
        None,
        store,
    )
}

fn sentinel(auth: Arc<AuthState>, handler_failure: bool) -> (Router, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let sentinel_calls = calls.clone();
    let handler = any(move |request: Request<Body>| {
        let calls = sentinel_calls.clone();
        async move {
            calls.fetch_add(1, Ordering::SeqCst);
            assert!(request
                .extensions()
                .get::<layer1_public::AuthenticatedSubject>()
                .is_some());
            if handler_failure {
                super::super::store_failure()
            } else {
                axum::response::IntoResponse::into_response(StatusCode::NO_CONTENT)
            }
        }
    });
    let router = Router::new()
        .route(AGENTS, handler.clone())
        .route(SANDBOXES, handler.clone())
        .route("/api/v1/agents/", handler.clone())
        .route("/api/v1/sandboxes/extra", handler)
        .route_layer(from_fn_with_state(auth, attach_subject));
    (router, calls)
}

async fn assert_store_failed(response: Response, evidence: bool) {
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json");
    assert_eq!(
        response
            .headers()
            .get_all("cma-create-attempt")
            .iter()
            .collect::<Vec<_>>(),
        if evidence {
            vec!["not-admitted-v1"]
        } else {
            vec![]
        }
    );
    assert_eq!(
        response
            .headers()
            .get_all(header::CACHE_CONTROL)
            .iter()
            .collect::<Vec<_>>(),
        if evidence { vec!["no-store"] } else { vec![] }
    );
    assert!(!response.headers().contains_key(header::RETRY_AFTER));
    let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap(),
        json!({
            "type": "https://spec.chrono-ai.fun/cma/1.0/problems/store-failed",
            "title": "store failed",
            "status": 503,
            "detail": "Authentication authority is temporarily unavailable.",
            "code": "store_failed",
            "retryable": false
        })
    );
}

fn failed_fallback(method: axum::http::Method, path: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(path)
        .header(nyxid_proxy::HEADER, "proxy-fixture")
        .header(header::COOKIE, "cma_session=fixture")
        .body(Body::empty())
        .unwrap()
}

#[tokio::test]
async fn disabled_proxy_with_failed_fallback_refuses_both_creates_before_the_handler() {
    use axum::http::Method;
    for (switch, expected) in [(None, false), (Some(false), false), (Some(true), true)] {
        let auth = unavailable_auth();
        let auth = match switch {
            Some(enabled) => auth.with_create_refusal_evidence(enabled),
            None => auth,
        };
        let (app, calls) = sentinel(auth.clone(), false);
        for path in [AGENTS, SANDBOXES] {
            let request = failed_fallback(Method::POST, path);
            assert!(auth.resolve_request(request.headers()).await.is_err());
            assert_store_failed(app.clone().oneshot(request).await.unwrap(), expected).await;
            assert_eq!(calls.load(Ordering::SeqCst), 0);
        }
    }
}

#[tokio::test]
async fn non_create_routes_keep_the_unmarked_store_failure() {
    use axum::http::Method;
    let (app, calls) = sentinel(unavailable_auth().with_create_refusal_evidence(true), false);
    for (method, path) in [
        (Method::GET, AGENTS),
        (Method::PUT, SANDBOXES),
        (Method::POST, "/api/v1/agents/"),
        (Method::POST, "/api/v1/sandboxes/extra"),
    ] {
        let response = app
            .clone()
            .oneshot(failed_fallback(method, path))
            .await
            .unwrap();
        assert_store_failed(response, false).await;
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }
}

async fn with_provider(status: StatusCode) -> (Arc<AuthState>, tokio::task::JoinHandle<()>) {
    use axum::{routing::get, Json};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let upstream = Router::new().route(
        "/userinfo",
        get(move || async move {
            let mut headers = axum::http::HeaderMap::new();
            if status == StatusCode::TOO_MANY_REQUESTS {
                headers.insert(
                    header::RETRY_AFTER,
                    axum::http::HeaderValue::from_static("30"),
                );
            }
            (
                status,
                headers,
                Json(json!({"sub": "fixture-subject", "permissions": ["cma:sandbox:use"]})),
            )
        }),
    );
    let handle = tokio::spawn(async move { axum::serve(listener, upstream).await.unwrap() });
    let auth = AuthState::in_memory(
        crate::http_projection_fixture::PROJECTION,
        AuthMode::Provider {
            base_url: base_url.clone(),
            client_id: "fixture-client".into(),
            client_secret: "fixture-value".into(),
            public_url: "https://cma.example.test".into(),
        },
        None,
    )
    .with_create_refusal_evidence(true);
    *auth.metadata.write().await = Some(ProviderMetadata {
        authorization_endpoint: format!("{base_url}/authorize"),
        token_endpoint: format!("{base_url}/token"),
        userinfo_endpoint: Some(format!("{base_url}/userinfo")),
        introspection_endpoint: None,
    });
    (auth, handle)
}

fn bearer_with_proxy(path: &str) -> axum::http::request::Builder {
    Request::post(path)
        .header(nyxid_proxy::HEADER, "proxy-fixture")
        .header(header::AUTHORIZATION, "Bearer fixture")
}

#[tokio::test]
async fn valid_fallback_reaches_handler_and_forged_request_header_proves_nothing() {
    let (auth, upstream) = with_provider(StatusCode::OK).await;
    for handler_failure in [false, true] {
        let (app, calls) = sentinel(auth.clone(), handler_failure);
        let response = app
            .oneshot(
                bearer_with_proxy(AGENTS)
                    .header("cma-create-attempt", "not-admitted-v1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        if handler_failure {
            assert_store_failed(response, false).await;
        } else {
            assert_eq!(response.status(), StatusCode::NO_CONTENT);
            assert_eq!(
                response
                    .headers()
                    .get_all("cma-create-attempt")
                    .iter()
                    .count(),
                0
            );
        }
    }
    upstream.abort();
}

#[tokio::test]
async fn identity_retry_response_marks_only_enabled_pre_handler_creates() {
    for enabled in [false, true] {
        for path in [AGENTS, SANDBOXES, "/api/v1/agents/"] {
            let (auth, upstream) = with_provider(StatusCode::TOO_MANY_REQUESTS).await;
            let (app, calls) = sentinel(auth.with_create_refusal_evidence(enabled), false);
            let response = app
                .oneshot(bearer_with_proxy(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(calls.load(Ordering::SeqCst), 0);
            assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
            assert_eq!(
                response
                    .headers()
                    .get_all("cma-create-attempt")
                    .iter()
                    .count(),
                usize::from(enabled && [AGENTS, SANDBOXES].contains(&path))
            );
            assert!(response.headers().contains_key(header::RETRY_AFTER));
            let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
            let problem: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(problem["code"], "identity_unavailable");
            assert_eq!(problem["retryable"], true);
            upstream.abort();
        }
    }
}

#[tokio::test]
async fn proxy_proof_rejection_has_no_create_refusal_evidence() {
    let auth = unavailable_auth()
        .with_create_refusal_evidence(true)
        .with_proxy_require_request_proof(true);
    let (app, calls) = sentinel(auth, false);
    let response = app
        .oneshot(failed_fallback(axum::http::Method::POST, AGENTS))
        .await
        .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        response
            .headers()
            .get_all("cma-create-attempt")
            .iter()
            .count(),
        0
    );
}

struct UnavailableAccounts;

#[async_trait::async_trait]
impl layer2_core::account_deletion::AccountStanding for UnavailableAccounts {
    async fn erasing(
        &self,
        _: &layer2_core::SubjectId,
    ) -> Result<bool, layer2_core::account_deletion::AccountDeletionError> {
        Err(layer2_core::account_deletion::AccountDeletionError::Unavailable)
    }
}

#[tokio::test]
async fn account_gate_store_failure_has_no_create_refusal_evidence() {
    let (auth, upstream) = with_provider(StatusCode::OK).await;
    // The provider fixture owns the only state reference before router assembly.
    let auth = auth.with_account_standing(Arc::new(UnavailableAccounts));
    let (app, calls) = sentinel(auth, false);
    let response = app
        .oneshot(bearer_with_proxy(AGENTS).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        response
            .headers()
            .get_all("cma-create-attempt")
            .iter()
            .count(),
        0
    );
    let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
    let problem: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(problem["code"], "store_failed");
    upstream.abort();
}
