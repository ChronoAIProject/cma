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
fn gateway_resource_and_permission_labels_are_distinct() {
    assert_eq!(Service::EventGateway.slug(), "cma-event-gateway");
    assert_eq!(Service::EventGateway.permission_prefix(), "cma-eg");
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

#[test]
fn mongo_authority_observes_the_environment_and_rejects_bad_values() {
    use std::{ffi::OsStr, process::Command};

    const KEY: &str = "CHRONO_MONGODB_AUTHORITY_MODE";
    const PROBE: &str = "CMA_SERVICE_AUTH_TEST_MONGO_AUTHORITY_EXPECTED";
    if let Ok(expected) = std::env::var(PROBE) {
        let expected = match expected.as_str() {
            "isolated" => Ok(MongoAuthorityMode::Isolated),
            "shared" => Ok(MongoAuthorityMode::SharedSchema),
            "bad label" => Err("MongoDB authority mode must be isolated or shared-schema"),
            "bad encoding" => Err("MongoDB authority mode must be valid UTF-8"),
            _ => panic!("unknown fixture expectation {expected}"),
        };
        assert_eq!(MongoAuthorityMode::from_env(KEY), expected);
        return;
    }

    let check = |value: Option<&OsStr>, expected| {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "authority::mongo_authority_observes_the_environment_and_rejects_bad_values",
            ])
            .env(PROBE, expected)
            .env_remove(KEY);
        if let Some(value) = value {
            command.env(KEY, value);
        }
        let output = command.output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{value:?}: {stdout}{}",
            String::from_utf8_lossy(&output.stderr),
        );
    };
    check(None, "isolated");
    check(Some(OsStr::new("isolated")), "isolated");
    check(Some(OsStr::new("shared-schema")), "shared");
    check(Some(OsStr::new("shared-schema ")), "bad label");
    check(Some(OsStr::new("")), "bad label");
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        check(
            Some(OsStr::from_bytes(b"shared-schema\xff")),
            "bad encoding",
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

#[tokio::test]
async fn introspection_refusal_order_and_expiry_boundaries() {
    const SERVICE_ID: &str = "abcdef01-2345-6789-abcd-ef0123456789";
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let issuer = format!("http://{}", listener.local_addr().unwrap());
    let access = json!({
        "active": true, "sub": "fixture-subject", "iss": issuer,
        "token_type": "access", "exp": u64::MAX, "permissions": ["fixture:read"]
    });
    let key = json!({
        "active": true, "sub": "fixture-subject", "iss": issuer, "aud": SERVICE_ID,
        "token_type": "api_key", "scope": "proxy", "iat": 1, "jti": "fixture-id",
        "permissions": ["fixture:read"]
    });
    let mut responses = BTreeMap::new();
    for (token, base, changes, absent) in [
        ("bearer-valid", &access, json!({}), &[][..]),
        (
            "bearer-other-service",
            &access,
            json!({"resource": ["fixture-other-service"]}),
            &[][..],
        ),
        (
            "bearer-control-subject",
            &access,
            json!({"sub": "owner\u{009f}"}),
            &[][..],
        ),
        (
            "bearer-blank-subject",
            &access,
            json!({"sub": "\u{3000}"}),
            &[][..],
        ),
        (
            "bearer-expired",
            &access,
            json!({"exp": 0}),
            &["permissions"][..],
        ),
        (
            "bearer-wrong-resource",
            &access,
            json!({"resource": []}),
            &["permissions"][..],
        ),
        (
            "bearer-no-permissions",
            &access,
            json!({}),
            &["permissions"][..],
        ),
        ("nyx_valid", &key, json!({}), &[][..]),
        (
            "nyx_valid_null_resource",
            &key,
            json!({"resource": null, "scope": "read\u{2003}proxy\twrite"}),
            &[][..],
        ),
        ("nyx_wrong_issuer", &key, json!({"iss": "service"}), &[][..]),
        ("nyx_wrong_audience", &key, json!({"aud": issuer}), &[][..]),
        (
            "nyx_wrong_type",
            &key,
            json!({"token_type": "access"}),
            &[][..],
        ),
        (
            "nyx_wrong_scope",
            &key,
            json!({"scope": "proxy:read Proxy"}),
            &[][..],
        ),
        ("nyx_has_resource", &key, json!({"resource": []}), &[][..]),
        (
            "nyx_valid_expiring",
            &key,
            json!({"exp": u64::MAX}),
            &[][..],
        ),
        ("nyx_no_active", &key, json!({"iat": 0}), &["active"][..]),
        (
            "nyx_inactive",
            &key,
            json!({"active": false}),
            &["permissions"][..],
        ),
        (
            "nyx_zero_issue",
            &key,
            json!({"iat": 0}),
            &["permissions"][..],
        ),
        ("nyx_future_issue", &key, json!({"iat": u64::MAX}), &[][..]),
        (
            "nyx_null_expiry",
            &key,
            json!({"exp": null}),
            &["permissions"][..],
        ),
        ("nyx_expired", &key, json!({"exp": 1}), &[][..]),
        ("nyx_no_permissions", &key, json!({}), &["permissions"][..]),
        (
            "nyx_bad_permissions",
            &key,
            json!({"permissions": ["fixture:read", 5]}),
            &[][..],
        ),
    ] {
        let mut response = base.as_object().unwrap().clone();
        response.extend(changes.as_object().unwrap().clone());
        for field in absent {
            response.remove(*field);
        }
        responses.insert(token, Value::Object(response));
    }
    let app = Router::new().route(
        "/oauth/introspect",
        post(move |Form(form): Form<BTreeMap<String, String>>| {
            let response = responses[form["token"].as_str()].clone();
            async move { Json(response) }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let auth = fixture_identity(&issuer);
    let key_auth = ServiceKeyAuth::new(auth.clone(), SERVICE_ID).unwrap();
    let headers = |token| {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            format!("Bearer {token}").parse().unwrap(),
        );
        headers
    };
    let accepted = auth.authenticate(&headers("bearer-valid")).await.unwrap();
    assert_eq!(accepted.subject, "fixture-subject");
    assert_eq!(accepted.expires_at, u64::MAX);
    assert_eq!(accepted.permissions, ["fixture:read"]);
    for (token, error) in [
        ("bearer-expired", AuthError::Unauthenticated),
        ("bearer-other-service", AuthError::Unauthenticated),
        ("bearer-control-subject", AuthError::Unauthenticated),
        ("bearer-blank-subject", AuthError::Unauthenticated),
        ("bearer-wrong-resource", AuthError::Unauthenticated),
        ("bearer-no-permissions", AuthError::Unavailable),
    ] {
        assert_eq!(
            auth.authenticate(&headers(token)).await.unwrap_err(),
            error,
            "{token}"
        );
    }
    for (token, expires_at) in [
        ("nyx_valid", None),
        ("nyx_valid_null_resource", None),
        ("nyx_valid_expiring", Some(u64::MAX)),
    ] {
        let accepted = key_auth.authenticate(&headers(token)).await.unwrap();
        assert_eq!(accepted.subject, "fixture-subject");
        assert_eq!(accepted.key_id, "fixture-id");
        assert_eq!(accepted.issued_at, 1);
        assert_eq!(accepted.expires_at, expires_at);
        assert_eq!(accepted.permissions, ["fixture:read"]);
    }
    for (token, error) in [
        ("nyx_wrong_issuer", AuthError::Unauthenticated),
        ("nyx_wrong_audience", AuthError::Unauthenticated),
        ("nyx_wrong_type", AuthError::Unauthenticated),
        ("nyx_wrong_scope", AuthError::Unauthenticated),
        ("nyx_has_resource", AuthError::Unauthenticated),
        ("nyx_no_active", AuthError::Unavailable),
        ("nyx_inactive", AuthError::Unauthenticated),
        ("nyx_zero_issue", AuthError::Unauthenticated),
        ("nyx_future_issue", AuthError::Unauthenticated),
        ("nyx_null_expiry", AuthError::Unauthenticated),
        ("nyx_expired", AuthError::Unauthenticated),
        ("nyx_no_permissions", AuthError::Unavailable),
        ("nyx_bad_permissions", AuthError::Unavailable),
    ] {
        assert_eq!(
            key_auth.authenticate(&headers(token)).await.unwrap_err(),
            error,
            "{token}"
        );
    }
    server.abort();
}

#[tokio::test]
async fn browser_logout_requires_one_exact_origin_and_one_cookie() {
    use cma_service_auth::browser::BrowserAuth;
    use std::sync::Arc;

    const ORIGIN: &str = "https://browser.example.test";
    let identity = fixture_identity("https://identity.example.test");
    let db = mongodb::Client::with_uri_str("mongodb://127.0.0.1:27017")
        .await
        .unwrap()
        .database("fixture");
    let browser = Arc::new(
        BrowserAuth::new(
            identity,
            &db,
            "eg_auth_sessions",
            ORIGIN,
            "/api/event-gateway",
            "/event-gateway",
            &[0; 32],
        )
        .unwrap(),
    );
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let url = format!("http://{}/auth/logout", listener.local_addr().unwrap());
    let server =
        tokio::spawn(async move { axum::serve(listener, browser.routes()).await.unwrap() });
    let http = reqwest::Client::new();

    for (origins, cookie, expected) in [
        (&[][..], "", 403),
        (&["https://other.example.test"][..], "", 403),
        (&[ORIGIN, ORIGIN][..], "", 403),
        (
            &[ORIGIN][..],
            "__Host-cma-event-gateway=wrong; __Host-cma-event-gateway=wrong",
            401,
        ),
        (&[ORIGIN][..], "__Host-cma-event-gateway=short", 204),
        (
            &[ORIGIN][..],
            "__Host-cma-event-gateway=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa!",
            204,
        ),
    ] {
        let mut request = http.post(&url).header(header::COOKIE, cookie);
        for origin in origins {
            request = request.header(header::ORIGIN, *origin);
        }
        let response = request.send().await.unwrap();
        assert_eq!(response.status().as_u16(), expected);
        if expected == 204 {
            assert_eq!(
                response.headers()[header::SET_COOKIE],
                "__Host-cma-event-gateway=; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=0"
            );
        }
    }
    server.abort();
}

#[tokio::test]
async fn bearer_header_bounds() {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let issuer = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new().route(
        "/oauth/introspect",
        post(|Form(form): Form<BTreeMap<String, String>>| async move {
            assert_eq!(form["token"].len(), 16_384);
            let token = form["token"].as_str();
            assert!(
                token.bytes().all(|byte| byte == b'x')
                    || token
                        .strip_prefix("nyx_")
                        .is_some_and(|suffix| suffix.bytes().all(|byte| byte == b'x'))
            );
            StatusCode::SERVICE_UNAVAILABLE
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let auth = fixture_identity(&issuer);
    let key_auth =
        ServiceKeyAuth::new(auth.clone(), "abcdef01-2345-6789-abcd-ef0123456789").unwrap();
    // The fixture returns a provider error for accepted headers.
    // One request per credential form verifies the exact accepted byte limit.
    let single_header = |value: &str| {
        let mut headers = HeaderMap::new();
        headers.insert(header::AUTHORIZATION, value.parse().unwrap());
        headers
    };
    for header in [
        "Bearer ".to_owned(),
        "bearer fixture".to_owned(),
        "Bearer foo bar".to_owned(),
        "Bearer foo\tbar".to_owned(),
        format!("Bearer {}", "x".repeat(16_385)),
    ] {
        assert_eq!(
            auth.authenticate(&single_header(&header))
                .await
                .unwrap_err(),
            AuthError::Unauthenticated
        );
    }
    let mut duplicate = single_header("Bearer one");
    duplicate.append(header::AUTHORIZATION, "Bearer two".parse().unwrap());
    assert_eq!(
        auth.authenticate(&duplicate).await.unwrap_err(),
        AuthError::Unauthenticated
    );
    assert_eq!(
        key_auth
            .authenticate(&single_header("Bearer ordinary"))
            .await
            .unwrap_err(),
        AuthError::Unauthenticated
    );
    let bearer = format!("Bearer {}", "x".repeat(16_384));
    let key = format!("Bearer nyx_{}", "x".repeat(16_380));
    assert_eq!(
        auth.authenticate(&single_header(&bearer))
            .await
            .unwrap_err(),
        AuthError::Unavailable
    );
    assert_eq!(
        key_auth
            .authenticate(&single_header(&key))
            .await
            .unwrap_err(),
        AuthError::Unavailable
    );
    server.abort();
}
