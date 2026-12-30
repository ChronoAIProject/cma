use axum::{
    extract::Form,
    http::{header, HeaderMap},
    routing::post,
    Json, Router,
};
use cma_service_auth::{AuthError, NyxIdAuth, Service, ServiceKeyAuth};
use serde_json::json;
use std::collections::BTreeMap;

#[test]
fn service_key_constructor_requires_a_lowercase_hyphenated_nonnil_uuid() {
    let identity = NyxIdAuth::new(
        "https://identity.example.test",
        Service::EventGateway,
        "fixture-client",
        "fixture-placeholder".to_owned(),
    )
    .unwrap();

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
    const SERVICE_ID: &str = "00000000-0000-0000-0000-000000000001";
    const NEEDED: &str = "fixture:read";
    const ADMIN: &str = "cma-eg:admin";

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
                    "api_key" => Json(json!({
                        "active": true, "sub": "fixture-subject", "iss": issuer,
                        "aud": SERVICE_ID, "token_type": "api_key", "scope": "read proxy",
                        "iat": 1, "jti": "fixture-id",
                        "permissions": ["fixture:read ", "Fixture:read", NEEDED]
                    })),
                    hint => panic!("unexpected token type hint {hint:?}"),
                }
            }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, introspection).await.unwrap() });
    let identity = NyxIdAuth::new(
        &issuer,
        Service::EventGateway,
        "fixture-client",
        "fixture-placeholder".to_owned(),
    )
    .unwrap();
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

    for (grants, expected) in [
        (&[][..], false),
        (&["fixture:read ", "Fixture:read", "cma:admin"][..], false),
        (
            &["fixture:admin", "cma-eg:admin ", "Cma-eg:admin"][..],
            false,
        ),
        (&["Fixture:read", ADMIN][..], true),
        (&["cma:admin", "fixture:read ", NEEDED, NEEDED][..], true),
    ] {
        bearer.permissions = grants.iter().map(|grant| (*grant).to_owned()).collect();
        key.permissions = bearer.permissions.clone();
        let result = if expected {
            Ok(())
        } else {
            Err(AuthError::Forbidden)
        };
        assert_eq!(bearer.require(NEEDED), result, "bearer {grants:?}");
        assert_eq!(key.require(NEEDED), result, "service key {grants:?}");
    }
}
