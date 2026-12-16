use super::*;
use axum::body::Body;
use axum::http::Request;
use layer1_public::AuthenticatedCaller;
use tower::ServiceExt as _;

fn application(fixture: &Fixture) -> Router {
    async fn probe(AuthenticatedCaller(caller): AuthenticatedCaller) -> StatusCode {
        if caller.authorization.allows(Capability::UseOwnSandboxes) {
            StatusCode::OK
        } else {
            StatusCode::FORBIDDEN
        }
    }
    Router::new()
        .route("/probe", get(probe))
        .route("/auth/session", get(probe))
        .layer(axum::middleware::from_fn_with_state(
            fixture.auth.clone(),
            crate::auth::attach_subject,
        ))
}

async fn request(app: &Router, path: &str) -> Response {
    app.clone()
        .oneshot(
            Request::get(path)
                .header(header::AUTHORIZATION, "Bearer independent-fixture-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap()
}

#[tokio::test]
async fn bearer_provider_rate_limits_and_outages_return_503_then_recover_without_login() {
    for (stage, path) in [
        ("discovery", "/probe"),
        ("introspection", "/probe"),
        ("userinfo", "/auth/session"),
    ] {
        for status in [
            StatusCode::TOO_MANY_REQUESTS,
            StatusCode::SERVICE_UNAVAILABLE,
        ] {
            let fixture = Fixture::new().await;
            let reply = match stage {
                "discovery" => &fixture.control.discovery,
                "userinfo" => &fixture.control.userinfo,
                _ => &fixture.control.introspection,
            };
            reply.write().await.status = status;
            let app = application(&fixture);
            let response = request(&app, path).await;
            assert_eq!(
                response.status(),
                StatusCode::SERVICE_UNAVAILABLE,
                "{stage}"
            );
            let bytes = axum::body::to_bytes(response.into_body(), 4096)
                .await
                .unwrap();
            let body: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(body["code"], "identity_unavailable");
            assert_eq!(body["retryable"], true);
            assert!(!String::from_utf8_lossy(&bytes).contains("fixture-token"));
            reply.write().await.status = StatusCode::OK;
            if status == StatusCode::TOO_MANY_REQUESTS {
                // A 429 without Retry-After retains a one-second negative backoff.
                tokio::time::pause();
                tokio::time::advance(Duration::from_secs(2)).await;
                tokio::time::resume();
            }
            assert_eq!(request(&app, path).await.status(), StatusCode::OK);
        }
    }
}

#[tokio::test]
async fn bearer_probe_never_calls_userinfo_even_when_it_is_unavailable() {
    let fixture = Fixture::new().await;
    fixture.auth.metadata().await.unwrap();
    let app = application(&fixture);
    for status in [
        StatusCode::UNAUTHORIZED,
        StatusCode::TOO_MANY_REQUESTS,
        StatusCode::SERVICE_UNAVAILABLE,
    ] {
        fixture.control.userinfo.write().await.status = status;
        let before = fixture.control.requests.load(Ordering::SeqCst);
        assert_eq!(request(&app, "/probe").await.status(), StatusCode::OK);
        assert_eq!(fixture.control.requests.load(Ordering::SeqCst), before + 1);
    }
}

#[tokio::test]
async fn bearer_refusal_stays_unauthenticated_and_missing_permission_stays_forbidden() {
    let fixture = Fixture::new().await;
    let app = application(&fixture);
    for status in [StatusCode::UNAUTHORIZED, StatusCode::FORBIDDEN] {
        fixture.control.userinfo.write().await.status = status;
        assert_eq!(
            request(&app, "/auth/session").await.status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(request(&app, "/probe").await.status(), StatusCode::OK);
        fixture.control.introspection.write().await.status = status;
        assert_eq!(
            request(&app, "/probe").await.status(),
            StatusCode::UNAUTHORIZED
        );
        fixture.control.introspection.write().await.status = StatusCode::OK;
    }
    fixture.control.userinfo.write().await.status = StatusCode::OK;
    *fixture.control.introspection.write().await = Reply::json(json!({"active": false}));
    assert_eq!(
        request(&app, "/probe").await.status(),
        StatusCode::UNAUTHORIZED
    );
    *fixture.control.introspection.write().await = Reply::json(json!({
        "active": true, "sub": "owner", "permissions": [],
    }));
    assert_eq!(
        request(&app, "/probe").await.status(),
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn bearer_transport_failure_and_timeout_return_unavailable() {
    let mut fixture = Fixture::new().await;
    Arc::get_mut(&mut fixture.auth).unwrap().set_fixture_http(
        reqwest::Client::builder()
            .timeout(Duration::from_millis(200))
            .build()
            .unwrap(),
    );
    fixture.control.introspection.write().await.delay = Duration::from_secs(1);
    let app = application(&fixture);
    assert_eq!(
        request(&app, "/probe").await.status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    fixture.control.introspection.write().await.delay = Duration::ZERO;
    assert_eq!(request(&app, "/probe").await.status(), StatusCode::OK);
    fixture.server.abort();
    tokio::task::yield_now().await;
    assert_eq!(
        request(&app, "/probe").await.status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
}
