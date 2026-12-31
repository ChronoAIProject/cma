use axum::{
    body::Body,
    extract::Form,
    http::{header, HeaderMap, StatusCode},
    response::Response,
    routing::post,
    Router,
};
use cma_service_auth::{AuthError, NyxIdAuth, Service, ServiceKeyAuth};
use serde_json::json;
use std::collections::BTreeMap;

#[path = "../support/service.rs"]
mod service;
use service::FIXTURE_SERVICE;

#[test]
fn issuer_and_client_configuration_require_exact_inputs() {
    for issuer in [
        "https://identity.example.test",
        "https://identity.example.test:8443/",
        "http://localhost",
        "http://127.0.0.1:12345",
        "http://[::1]:12345/",
    ] {
        assert_eq!(
            NyxIdAuth::new(issuer, FIXTURE_SERVICE, "client", "x".repeat(8192))
                .unwrap()
                .issuer(),
            issuer.trim_end_matches('/')
        );
    }

    for issuer in [
        "http://identity.example.test",
        "ftp://identity.example.test",
        "http://localhost.example.test",
        "https://name@identity.example.test",
        "https://:password@identity.example.test",
        "https://identity.example.test/?",
        "https://identity.example.test/#",
        "https://identity.example.test/other",
        "https://identity.example.test\\",
        "urn:fixture",
    ] {
        assert_eq!(
            NyxIdAuth::new(issuer, FIXTURE_SERVICE, "client", "fixture".into()).unwrap_err(),
            AuthError::Configuration,
            "{issuer:?}"
        );
    }

    let issuer = "https://identity.example.test";
    let last_id = "é".repeat(128);
    assert!(NyxIdAuth::new(issuer, FIXTURE_SERVICE, &last_id, "x".into()).is_ok());
    for client in ["", "  ", "\u{007f}", &(last_id + "x")] {
        assert_eq!(
            NyxIdAuth::new(issuer, FIXTURE_SERVICE, client, "fixture".into()).unwrap_err(),
            AuthError::Configuration
        );
    }
    for length in [0, 8193] {
        assert_eq!(
            NyxIdAuth::new(issuer, FIXTURE_SERVICE, "client", "x".repeat(length)).unwrap_err(),
            AuthError::Configuration
        );
    }
}

#[test]
fn nyx_debug_exposes_only_the_retained_public_endpoints() {
    let auth = NyxIdAuth::new(
        "https://identity.example.test:8443/",
        FIXTURE_SERVICE,
        "fixture-client",
        "fixture-placeholder".into(),
    )
    .unwrap();
    assert_eq!(
        format!("{auth:?}"),
        concat!(
            "NyxIdAuth { issuer: \"https://identity.example.test:8443\", ",
            "resource: \"https://identity.example.test:8443/api/v1/proxy/s/cma-event-gateway\", .. }"
        )
    );
}

#[tokio::test]
async fn bearer_and_service_key_reject_bad_status_and_oversized_introspection() {
    const SERVICE_ID: &str = "abcdef01-2345-6789-abcd-ef0123456789";
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let issuer = format!("http://{}", listener.local_addr().unwrap());
    let expected_issuer = issuer.clone();
    let router = Router::new().route(
        "/oauth/introspect",
        post(move |Form(form): Form<BTreeMap<String, String>>| {
            let issuer = expected_issuer.clone();
            async move {
                let mut body = match form["token_type_hint"].as_str() {
                    "access_token" => json!({
                        "active": true, "sub": "fixture-subject", "iss": issuer,
                        "exp": u64::MAX, "token_type": "access", "permissions": [],
                    }),
                    "api_key" => json!({
                        "active": true, "sub": "fixture-subject", "iss": issuer,
                        "aud": SERVICE_ID, "token_type": "api_key", "scope": "proxy",
                        "iat": 1, "jti": "fixture-id", "permissions": [],
                    }),
                    hint => panic!("unexpected token type hint {hint:?}"),
                };
                let (status, length) = match form["token"].as_str() {
                    "nyx_maximum" => (StatusCode::from_u16(299).unwrap(), 65_536),
                    "nyx_oversize" => (StatusCode::OK, 65_537),
                    "nyx_redirect" => (StatusCode::MULTIPLE_CHOICES, 65_536),
                    "nyx_inactive" => {
                        body["active"] = false.into();
                        (StatusCode::OK, 65_536)
                    }
                    token => panic!("unexpected fixture token {token:?}"),
                };
                let mut bytes = serde_json::to_vec(&body).unwrap();
                bytes.resize(length, b' ');
                Response::builder()
                    .status(status)
                    .body(Body::from(bytes))
                    .unwrap()
            }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let bearer = NyxIdAuth::new(&issuer, FIXTURE_SERVICE, "client", "fixture".into()).unwrap();
    let key = ServiceKeyAuth::new(bearer.clone(), SERVICE_ID).unwrap();

    for (token, expected) in [
        ("nyx_maximum", Ok("fixture-subject")),
        ("nyx_oversize", Err(AuthError::Unavailable)),
        ("nyx_redirect", Err(AuthError::Unavailable)),
        ("nyx_inactive", Err(AuthError::Unauthenticated)),
    ] {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            format!("Bearer {token}").parse().unwrap(),
        );
        let access_result = bearer.authenticate(&headers).await;
        let key_result = key.authenticate(&headers).await;
        assert_eq!(
            access_result.as_ref().map(|view| view.subject.as_str()),
            expected.as_ref().copied(),
            "bearer {token}"
        );
        assert_eq!(
            key_result.as_ref().map(|view| view.subject.as_str()),
            expected.as_ref().copied(),
            "service key {token}"
        );
    }
    server.abort();
}
