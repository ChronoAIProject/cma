use axum::{
    body::to_bytes,
    extract::Form,
    http::{header, HeaderMap, StatusCode},
    response::IntoResponse,
    routing::post,
    Json, Router,
};
use cma_service_auth::{
    mongodb_authority::MongoAuthorityMode, AuthError, NyxIdAuth, Service, ServiceKeyAuth,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[path = "../support/service.rs"]
mod service;
use service::FIXTURE_SERVICE;

fn fixture_identity(issuer: &str) -> NyxIdAuth {
    NyxIdAuth::new(
        issuer,
        FIXTURE_SERVICE,
        "fixture-client",
        "fixture-placeholder".to_owned(),
    )
    .unwrap()
}

#[test]
fn service_key_constructor_requires_a_lowercase_hyphenated_nonnil_uuid() {
    let identity = fixture_identity("https://identity.example.test");

    for input in [
        "00000000-0000-0000-0000-000000000001",
        "10000000-0000-0000-0000-000000000000",
        "abcdef01-2345-6789-abcd-ef0123456789",
        "ffffffff-ffff-ffff-ffff-ffffffffffff",
    ] {
        assert!(
            ServiceKeyAuth::new(identity.clone(), input).is_ok(),
            "{input}"
        );
    }

    for input in [
        "00000000-0000-0000-0000-000000000000",
        "00000000-0000-0000-0000-00000000001",
        "00000000-0000-0000-0000-0000000000001",
        "00000000-0000-0000-0000-00000000000A",
        "00000000-0000-0000-0000-00000000000g",
        "00000000-0000-0000-0000-0000000000é",
        "00000000_0000-0000-0000-000000000001",
        "00000000-0000_0000-0000-000000000001",
        "00000000-0000-0000_0000-000000000001",
        "00000000-0000-0000-0000_000000000001",
        "00000000-0000-0000-0000-0000000000-1",
        " 00000000-0000-0000-0000-000000000001",
    ] {
        assert_eq!(
            ServiceKeyAuth::new(identity.clone(), input).unwrap_err(),
            AuthError::Configuration,
            "input {input:?}",
        );
    }
}

#[tokio::test]
async fn both_principals_require_an_exact_permission_or_the_configured_admin_grant() {
    const SERVICE_ID: &str = "abcdef01-2345-6789-abcd-ef0123456789";
    const NEEDED: &str = "fixture:read";

    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let issuer = format!("http://{}", listener.local_addr().unwrap());
    let fixture_issuer = issuer.clone();
    let introspection = Router::new().route(
        "/oauth/introspect",
        post(move |Form(form): Form<BTreeMap<String, String>>| {
            let issuer = fixture_issuer.clone();
            async move {
                match form["token_type_hint"].as_str() {
                    "access_token" => Json(json!({
                        "active": true, "sub": "fixture-subject", "iss": issuer,
                        "exp": u64::MAX, "token_type": "access",
                        "permissions": ["fixture:read ", "Fixture:read", NEEDED]
                    })),
                    "api_key" => {
                        assert_eq!(form["service_id"], SERVICE_ID);
                        Json(json!({
                            "active": true, "sub": "fixture-subject", "iss": issuer,
                            "aud": SERVICE_ID, "token_type": "api_key", "scope": "read proxy",
                            "iat": 1, "jti": "fixture-id",
                            "permissions": ["fixture:read ", "Fixture:read", NEEDED]
                        }))
                    }
                    hint => panic!("unexpected token type hint {hint:?}"),
                }
            }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, introspection).await.unwrap() });
    let identity = fixture_identity(&issuer);
    let key_auth = ServiceKeyAuth::new(identity.clone(), SERVICE_ID).unwrap();
    let mut headers = HeaderMap::new();
    headers.insert(
        header::AUTHORIZATION,
        "Bearer fixture-access".parse().unwrap(),
    );
    let mut bearer = identity.authenticate(&headers).await.unwrap();
    headers.insert(header::AUTHORIZATION, "Bearer nyx_fixture".parse().unwrap());
    let mut key = key_auth.authenticate(&headers).await.unwrap();
    server.abort();

    assert_eq!(bearer.subject, "fixture-subject");
    assert_eq!(bearer.expires_at, u64::MAX);
    assert_eq!(key.subject, "fixture-subject");
    assert_eq!(key.key_id, "fixture-id");
    assert_eq!(key.issued_at, 1);
    assert_eq!(key.expires_at, None);
    assert_eq!(
        bearer.permissions,
        ["fixture:read ", "Fixture:read", NEEDED]
    );
    assert_eq!(key.permissions, ["fixture:read ", "Fixture:read", NEEDED]);
    assert_eq!(bearer.require(NEEDED), Ok(()));
    assert_eq!(key.require(NEEDED), Ok(()));

    let prefix = FIXTURE_SERVICE.permission_prefix();
    let admin = format!("{prefix}:admin");
    let padded_admin = format!("{admin} ");
    let wrong_case_admin = format!("{prefix}:Admin");
    let cases: &[(&[&str], Result<(), AuthError>)] = &[
        (&[], Err(AuthError::Forbidden)),
        (
            &["fixture:read ", "Fixture:read", "fixture:admin"],
            Err(AuthError::Forbidden),
        ),
        (&[padded_admin.as_str()], Err(AuthError::Forbidden)),
        (&[wrong_case_admin.as_str()], Err(AuthError::Forbidden)),
        (&["fixture:write", "fixture:admin", admin.as_str()], Ok(())),
        (&["fixture:admin", "fixture:read ", NEEDED, NEEDED], Ok(())),
    ];
    for (grants, expected) in cases {
        bearer.permissions = grants.iter().map(|grant| (*grant).to_owned()).collect();
        key.permissions = bearer.permissions.clone();
        assert_eq!(&bearer.require(NEEDED), expected, "bearer {grants:?}");
        assert_eq!(&key.require(NEEDED), expected, "service key {grants:?}");
    }
}

#[test]
fn mongo_authority_requires_exact_opt_in() {
    use MongoAuthorityMode::{Isolated, SharedSchema};

    assert_eq!(MongoAuthorityMode::default(), Isolated);
    for (input, mode) in [
        (None, Isolated),
        (Some("isolated"), Isolated),
        (Some("shared-schema"), SharedSchema),
    ] {
        assert_eq!(MongoAuthorityMode::parse(input), Ok(mode));
    }
    for input in [
        "",
        "ISOLATED",
        "isolated ",
        " shared-schema",
        "shared-schem",
        "shared-schema\0",
        "Shared-schema",
        "shared_schema",
        "shared-schema\u{a0}",
    ] {
        assert_eq!(
            MongoAuthorityMode::parse(Some(input)),
            Err("MongoDB authority mode must be isolated or shared-schema"),
            "input {input:?}",
        );
    }
}

#[tokio::test]
async fn auth_error_responses_preserve_status_detail_and_cache_control() {
    for (error, status, detail) in [
        (
            AuthError::Unauthenticated,
            StatusCode::UNAUTHORIZED,
            "valid service authorization is required",
        ),
        (
            AuthError::Forbidden,
            StatusCode::FORBIDDEN,
            "service permission is required",
        ),
        (
            AuthError::Unavailable,
            StatusCode::SERVICE_UNAVAILABLE,
            "NyxID authorization is temporarily unavailable",
        ),
        (
            AuthError::Configuration,
            StatusCode::SERVICE_UNAVAILABLE,
            "invalid NyxID configuration",
        ),
    ] {
        assert_eq!(error.to_string(), detail);
        let response = error.into_response();
        assert_eq!(response.status(), status);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json");
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body, json!({"status": status.as_u16(), "detail": detail}));
    }
}
