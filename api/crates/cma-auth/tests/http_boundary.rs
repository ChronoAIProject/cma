#![cfg(feature = "test-support")]

#[path = "../../cma/src/auth/http_projection.rs"]
mod http_projection;

use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
    middleware::from_fn_with_state,
};
use cma_auth::auth::{attach_subject, persistence::MemoryAuthStore, router, AuthMode, AuthState};
use cma_auth::{AuthStore, BrowserLogin, SecretDigest};
use layer1_public::AuthenticatedSubject;
use layer2_core::{
    resource_access::{CallerContext, CredentialContext, CredentialSource, ResourceActor},
    Authorization, Caller, SubjectId,
};
use serde_json::{json, Value};
use std::{
    sync::Arc,
    time::{Duration, SystemTime},
};
use tower::ServiceExt;

#[tokio::test]
async fn the_browser_session_uses_only_a_current_stored_login_for_the_cookie() {
    let store = Arc::new(MemoryAuthStore::default());
    let now = SystemTime::now();
    for (cookie, expiry) in [
        ("current-fixture", now + Duration::from_secs(600)),
        ("expired-fixture", now - Duration::from_secs(600)),
    ] {
        store
            .put_browser_login(BrowserLogin {
                id: SecretDigest::identify("browser-login", cookie),
                subject: SubjectId::new("fixture-owner"),
                expires_at: expiry,
            })
            .await
            .unwrap();
    }
    let auth = AuthState::with_store(
        http_projection::PROJECTION,
        AuthMode::Provider {
            base_url: "http://127.0.0.1:1".into(),
            public_url: "https://example.test".into(),
            client_id: "fixture".into(),
            client_secret: "fixture-secret".into(),
        },
        None,
        store,
    );
    let app = router(auth.clone()).layer(from_fn_with_state(auth, attach_subject));

    for (cookie, status, authenticated) in [
        ("current-fixture", StatusCode::OK, true),
        ("expired-fixture", StatusCode::UNAUTHORIZED, false),
        ("missing-fixture", StatusCode::UNAUTHORIZED, false),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::get("/auth/session")
                    .header(header::COOKIE, format!("cma_session={cookie}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), status);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["authenticated"], authenticated);
        if authenticated {
            assert_eq!(body["subject"], "fixture-owner");
            assert_eq!(body["api_commands"], false);
        } else {
            assert_eq!(
                body,
                json!({"authenticated": false, "silent_sign_in": false})
            );
        }
    }
}

#[tokio::test]
async fn invalid_present_resource_authority_wins_over_the_optional_caller() {
    let auth = AuthState::in_memory(
        http_projection::PROJECTION,
        AuthMode::Trusted {
            subject: "fixture".into(),
        },
        None,
    );
    let app = router(auth);
    let subject = SubjectId::new("fixture-owner");
    let mut request = Request::get("/auth/session").body(Body::empty()).unwrap();
    request
        .extensions_mut()
        .insert(AuthenticatedSubject(SubjectId::new("another-fixture")));
    request.extensions_mut().insert(CallerContext {
        caller: Caller::new(subject.clone(), Authorization::none()),
        credential: CredentialContext {
            issuer: "https://example.test".into(),
            subject: subject.clone(),
            credential_id: "fixture-credential".into(),
        },
        credential_source: CredentialSource::Retained,
        actor: ResourceActor::Api {
            subject,
            delegation_id: None,
        },
        memberships: vec![],
    });

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "application/problem+json"
    );
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(
        body,
        json!({
            "type": "https://spec.chrono-ai.fun/cma/1.0/problems/not-authenticated",
            "title": "not authenticated",
            "status": 401,
            "detail": "This operation requires an authenticated subject.",
            "code": "not_authenticated"
        })
    );
}
